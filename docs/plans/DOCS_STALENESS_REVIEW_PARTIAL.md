<!-- markdownlint-disable MD038 -->

# docs-staleness-review wf_047952dc-15d (killed) — recovered results

Source: subagents/workflows/wf_047952dc-15d/journal.jsonl (40 completed agents). Run aborted after 134 agents; cross-doc phase never ran.

## TEST_SET.md 1-51

agent ac50cfabf623713c7

**Summary:** The file is mostly current: the paths, the make_subset/viewer behaviour, the label counts (which add up to about 9.3k) and the venv's torch 2.15 + CUDA 13.4 (pyproject cu134) all check out. The stale or conflicting parts are the "full set, not run yet" status, the drive size (22 TB against a 24 TB drive), the image-format and video counts that differ from the 2026-11-17 snapshot in IMPORT_READS_PLAN, and the "(bug)" heading on a fix that has landed.

- L5 [contradiction] Other docs record full-set outputs that already exist, so "not run yet" is stale. Only the full k-NN verify is still unrun.
  - quote: ``D:\PhotoGallery\eval` (full set, not run yet)`
  - evidence: docs/plans/OPEN_ITEMS.md:44-45: full-set SSCD embeddings `D:\PhotoGallery\eval\emb_sscd_fp16.npy`, 187,806 rows of 512 fp16, plus a cross-group verify file from 2026-11-09. docs/plans/TIER2_ANN_BAKEOFF_PLAN.md:20-22 (Done): embeddings of the 187,806 test images in `<data root>\eval_ann`. docs/eval/VERIFIER.md:41 lists only the full k-NN verify as not run. Line 23 of this doc also checks counts against a full-set `files.txt` of 187,806 rows. These are doc-to-doc checks. The D:\PhotoGallery folders were not read.
- L24 [wrong-value] The 192 non-JPEG images are only PNG and WebP. The folder has no BMP or GIF, so the list of formats is wrong. There is also a JPEG count mismatch: 187,614 here against 187,616 in the later snapshot.
  - quote: `of them 187,614 are `.jpg` and 192 are `.png`, `.webp`, `.bmp` or `.gif`.`
  - evidence: docs/plans/IMPORT_READS_PLAN.md:16-17 (snapshot of 2026-11-17) on `D:\PhotoGallery\datasets\pinterest`: "187,616 JPEGs ... 141 PNG, 51 WebP, no GIF/TIFF/BMP" (141 + 51 = 192). eval/common.py:70 IMAGE_EXTS also includes `.jpeg`, which this sentence leaves out.
- L25 [contradiction] The later snapshot of the same folder counts 1,712 videos. That leaves 10 of the 1,722 non-image files unaccounted for, so "1,722 files are videos" is contradicted.
  - quote: `The other **1,722 files are videos** (189,528 − 187,806), excluded for now.`
  - evidence: docs/plans/IMPORT_READS_PLAN.md:17: "875 WebM + 837 MP4 (4.1 GB)" = 1,712 videos, against 189,528 − 187,806 = 1,722 here. A recount is needed to say which count is right. The data folder was not read.
- L13 [wrong-value] E: is a 24 TB drive (Seagate Exos ST24000NM001H). "22 TB" is its binary capacity (about 21.8 TiB), so the size gives the wrong model class and mixes units with newer docs.
  - quote: `E: 22 TB Exos HDD (21.4 TB used)`
  - evidence: docs/plans/FAST_FIRST_IMPORT_PLAN.md:429: "E: (a 24 TB SATA HDD, ST24000NM001H)". docs/plans/IMPORT_READS_PLAN.md:18: "E: (Seagate Exos 24 TB ...)". docs/plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md:5: "E: (24 TB HDD)".
- L47 [status-stale] The heading presents the collision as an open bug, but the fix is in the code and the body of the section says so.
  - quote: `## Eval viewer: port collision (bug)`
  - evidence: eval/viewer.py:381-391: class Server sets allow_reuse_address = False and SO_EXCLUSIVEADDRUSE in server_bind. eval/viewer.py:396-407: --port defaults to 8765 and the viewer tries the next 20 ports on OSError.

**Owner decisions:**

- {"line":39,"question":"Was the 090 → 679 split also applied on D:? The doc still says \"D: after the k-NN run\", and the full k-NN run has not happened.","context":"VERIFIER.md:203 says dups2/090 was split (090 + 679). VERIFIER.md:36-38 reports \"697 of 698\" duplicates, which the subset runs give, and the subset is built from D:\\PhotoGallery\\datasets\\pinterest (eval/make_subset.py, eval/common.py:55-58). So D: may already hold 679. VERIFIER.md:41 says the full k-NN run is still not run. Reading D: would settle it, and that was out of scope here. If D: is split, the wording should be \"E: and D: done\". If not, the pending note stays and the subset's 698-pair figures need a caveat."}
- {"line":45,"quote":"Finding it needs a full-set run.","question":"Should the search for the nine missing partners use the full-set embeddings that already exist, or does it still wait for the full k-NN verify, which is on hold?","context":"Full-set SSCD embeddings exist in D:\\PhotoGallery\\eval (OPEN_ITEMS.md:44-45) and in eval_ann (TIER2_ANN_BAKEOFF_PLAN.md:20-22). A nearest-neighbour lookup of the 9 single-file folders against them may be enough without a full verify run. OPEN_ITEMS.md:44-47 asks the owner to confirm whether full-set runs are on hold. OPEN_ITEMS.md:46 also wrongly says this doc no longer has the \"full set, not run yet\" wording: line 5 still has it."}

## README.md 1-77

agent a478886ca33fd677f

**Summary:** docker/README.md is mostly current, but parts of tools/linux.py have moved on. The checks now run with seccomp unconfined, the HEAD export is a shallow clone rather than a `git archive`, and the image is rebuilt on every command. The doc also misses the Node pins, the test volumes (pg-test-volume and pg-ram-volume), PG_LINUX_CACHE and the linux-driver OUT mount, and it wrongly says the repository's `target` folder is not touched.

- L35 [wrong-behavior] The checks no longer keep Docker's default seccomp profile. `just check-linux` / `check-linux-head` start their container with `--security-opt seccomp=unconfined`, the same flag the bench runs get. The fuzzer, linux-driver, linux-shell and ann-worker do keep the default profile.
  - quote: `The checks and the fuzzer keep the default profile.`
  - evidence: tools/linux.py:345-348 `CHECK_FLAGS = ["--security-opt", "seccomp=unconfined"]` (the mount-watch kernel test creates a user namespace, and the default profile refuses `unshare` for a non-root user); tools/linux.py:318 `flags=CHECK_FLAGS` in check(); fuzz() at tools/linux.py:385-387 passes no flags. Added in 1b1c59bf.
- L15 [wrong-behavior] The HEAD export is no longer a `git archive`. It is a shallow `git clone --depth 1` of the repository, checked out at HEAD in target/linux-head and mounted at /head, so git works inside it.
  - quote: `the same, on the committed HEAD (a `git archive` of it), uncommitted changes left out`
  - evidence: tools/linux.py:147-169 export_head runs `git clone --quiet --no-checkout --depth 1` and then `git checkout --detach <HEAD>`; tools/linux.py:61 HEAD_FOLDER = target/linux-head; commit 917778b0 "Linux launcher: the HEAD export is a shallow clone, so git works in it".
- L22 [wrong-behavior] tools/linux.py now runs a build of the image on every command, not only when the image is missing. Docker's layer cache makes an up-to-date build a quick no-op, and a changed pin rebuilds the layers that use it.
  - quote: `It builds an image when it is missing, passes the versions in, and mounts`
  - evidence: tools/linux.py:102-106 ensure_image: "Builds the image on every call: the pins are build arguments, so a changed pin rebuilds the layers that use it ... An image that merely exists may be stale." It calls build(target, tag) unconditionally. Introduced in 94c4dec0 (git log -S "Builds the image on every call").
- L23 [wrong-value] The list of pins passed as build arguments is incomplete. tools/linux.py also passes `node_version` and `node_linux_x64_sha256`, which the Dockerfile uses to install Node for markdownlint and npm.
  - quote: `The images are built with the versions the Justfile pins (`just_version`, `cargo_deny_version`, `cargo_machete_version`, `cargo_modules_version`, `cargo_fuzz_version`, `sccache_version`, `qt_version`, `aqtinstall_commit`, `exiftool_version`, `exiftool_source_url`, `exiftool_source_sha256`, `uv_version`)`
  - evidence: tools/linux.py:49-50 PINS has "NODE_VERSION": "node_version" and "NODE_LINUX_X64_SHA256": "node_linux_x64_sha256"; docker/Dockerfile ARG NODE_VERSION / ARG NODE_LINUX_X64_SHA256 and the nodejs.org download step; Justfile:121-122.
- L26 [contradiction] Two pins are written twice. The Dockerfile carries `uv_version` as the default of its global `ARG UV_VERSION=0.13.13`, and `rustup_init_sha256` as `ARG RUSTUP_INIT_SHA256=b1c8...` (linux.py does not pass that one). tools/test_ci_files.py keeps each copy equal to the Justfile.
  - quote: `gungraun version in `Cargo.lock`, so each version is written once.`
  - evidence: docker/Dockerfile: `ARG UV_VERSION=0.13.13` (comment: "a test (tools/test_ci_files.py) fails when the two differ, so a bump changes both") and `ARG RUSTUP_INIT_SHA256=b1c8cb14...` ("checked against the pin in the Justfile (rustup_init_sha256)"); Justfile:22 rustup_init_sha256; tools/test_ci_files.py:170-174; tools/linux.py:43-58 PINS has no RUSTUP_INIT_SHA256.
- L50 [wrong-behavior] The launcher does write under the repository's `target`. Every command creates `target/linux-head` and mounts it at /head. check-linux-head, perf, linux-bench and fuzz-smoke empty that folder and refill it with a clone of HEAD. Build output itself does go to the volume.
  - quote: `The repository's own `target`   folder is not touched.`
  - evidence: tools/linux.py:61 `HEAD_FOLDER = REPO / "target" / "linux-head"`; tools/linux.py:141-144 mounts() runs HEAD_FOLDER.mkdir and adds `-v .../target/linux-head:/head`; tools/linux.py:172-183 refresh_head deletes the folder's contents and re-clones; it is called from check(head=True) and head_run().
- L50 [other] The volume list leaves out two volumes the checks create and mount. `pg-test-volume` is at /test-volume (PG_TEST_DIR). `pg-ram-volume` is an ext4 file system on the Docker VM's /dev/ram0, mounted at /other-volume (PG_TEST_OTHER_VOLUME, for the park test); a restart of the Docker VM empties it. The list also leaves out PG_LINUX_CACHE, which replaces all the named volumes with folders under a host folder. That makes "The compiled state is in Docker's named volumes" (line 30) only the default.
  - quote: `- Build output (`/cargo-target`), the registry (`/home/pg/.cargo/registry`) and the git checkouts (`/home/pg/.cargo/git`)   are Docker named volumes: `pg-cargo-target`, `pg-cargo-registry` and `pg-cargo-git`.`
  - evidence: tools/linux.py:280-307 other_volume() / test_volume() (RAM_VOLUME = "pg-ram-volume", "pg-test-volume"), used by check() at tools/linux.py:317-319; tools/linux.py:109-126 cache_mounts() uses folders under PG_LINUX_CACHE when it is set (also eval at 402-408); the linux.py docstring at lines 19-20. Added in 98a9306e.
- L69 [other] The list of mounted host folders is incomplete. `just linux-driver OUT` mounts the host folder OUT at /out, and with PG_LINUX_CACHE set its folders are mounted too. shared_or_fail checks every drive-path `-v` source, these included. target/linux-head is also mounted, but it lies under the checkout.
  - quote: `The folders the recipes mount: the checkout,   `PG_BENCH_DATA_SOURCE`, `PG_JPEG_SRC_DIR`, `PG_JPEG_ENC_DIR`, and the folders of an ANN job (by default under   `PG_CACHE_DIR`'s `ann`).`
  - evidence: tools/linux.py:480 driver() mounts `-v {posix(folder)}:/out`; tools/linux.py:113-118 PG_LINUX_CACHE folders; tools/linux.py:186-194 mount_sources takes every `X:/...` -v source; tools/linux.py:239 run() calls shared_or_fail.
- L58 [other] The chown command only covers the three cargo volumes. The doc lists other volumes that `pg` must write and that have the same problem: `pg-sccache` (/sccache), `pg-bench` (/bench) and `pg-eval` (/eval). The test volumes are handed over by tools/linux.py itself (owned_volume), and the doc does not say so.
  - quote: `A volume made by another user cannot be written by `pg`. The fix is to hand it to `pg` once:`
  - evidence: tools/linux.py:120-137 also mounts pg-bench:/bench and pg-sccache:/sccache; tools/linux.py:408-409 pg-eval:/eval; tools/linux.py:249-273 owned_volume chowns only pg-test-volume and pg-ram-volume ("as docker/README.md does for the caches").
- L32 [wrong-behavior] The description is slightly incomplete. The cargo-deny step is retried up to three times (30 s apart) before a failure stops the run, as CI does. The skip check also catches the `<tool> not found: skipped` form, not only `skipped:`.
  - quote: ``docker/check.py` runs the steps of CI's Linux job in CI's order and stops at the first failure. It also fails when a test prints `skipped:` (the test checked nothing).`
  - evidence: docker/check.py:31 `SKIPPED = re.compile(r"skipped: |: skipped$")`; docker/check.py:72-86 retried(), attempts=3 with time.sleep(30), used for the deny step at check.py:100-106.
- L27 [wrong-behavior] No step checks for the arguments. The version ARGs simply have no defaults, so a build without them fails later, at the first step that uses an empty value: tools/install_exiftool.py gets `--url ""`. UV_VERSION and RUSTUP_INIT_SHA256 do have defaults. A failure "on purpose" suggests a check that does not exist.
  - quote: `without the build arguments the Dockerfile fails on purpose.`
  - evidence: docker/Dockerfile ARG JUST_VERSION ... ARG NODE_LINUX_X64_SHA256 have no defaults, and there is no `${VAR:?}`-style guard (`git log -S ':?' -- docker/Dockerfile` is empty); the first use is `RUN python3 /opt/pg/install_exiftool.py --url "${EXIFTOOL_SOURCE_URL}" ...`; tools/install_exiftool.py:53 urlopen(url).
- L77 [other] The reference gives no path, and the commit it names is neither the commit that last changed the plan nor the last that contained it. The plan is docs/temp/S17_7_PLAN.md. It was last modified in 56bd08c3 and deleted in edb432f3 (2026-11-14), whose parent is c176797f. 7086cc5 does still contain it, with the same content, so `git show 7086cc5:docs/temp/S17_7_PLAN.md` works. Without the path a reader cannot find the file.
  - quote: `the S-17.7 plan (removed 2026-11-14; last committed at 7086cc5)`
  - evidence: `git log --oneline -- docs/temp/S17_7_PLAN.md` shows edb432f3 (delete) and 56bd08c3; `git cat-file -e 7086cc5:docs/temp/S17_7_PLAN.md` succeeds; edb432f3^ = c176797f.

**Owner decisions:**

- {"line":19,"question":"Should the linux-driver row keep presenting WSL as where the binary runs, now that the doc (line 77) and REFACTOR_DESIGN.md say WSL is retired?","context":"Line 19 says the headless pg-driver is \"a binary to run elsewhere (WSL only runs binaries)\", and the Justfile (line 277) and the tools/linux.py docstring also name WSL. Line 77 and docs/reference/REFACTOR_DESIGN.md:20 say WSL is retired (62b4540). The two fit if WSL is retired only for builds and checks and still used to run binaries. If WSL is retired outright, the linux-driver wording, and probably the recipe's purpose, needs restating."}

## MODELS.md 1-318

agent adb08139524f4cee3

**Summary:** The figures are internally consistent: every GPU-hours value matches its img/s, and the referenced code (accel.SSCDExport, CALIB_IMAGES = 512, models.SSCD and GeM, the evaluate.py outputs, compute_dihedral) is still there. A few pieces are stale. There is a dangling "Bugs found" reference, the transformers version is out of date, and the cosine column contradicts its own header. The second-model "Suggested B/16 in the first pass" framing has been superseded by PLAN §9 decisions 2 and 6. There are also small arithmetic and ordering errors.

- L152 [broken-link] There is no section called "Bugs found" in MODELS.md (or in docs/eval/). The bug write-ups are the headings "Bug: SSCD breaks in fp16" (line 300) and "Bug: R@k undercounted groups of 3+" (line 314).
  - quote: `Same weights exported to ONNX (`accel.SSCDExport`: BatchNorm folded, fp16-safe GeM; see "Bugs found"),`
  - evidence: grep of '^#' in docs/eval/MODELS.md shows only the two "Bug: ..." headings. `git show ff8b1526 -- docs/eval/MODELS.md` shows the file was created with the "see \"Bugs found\"" text and the "## Bug: SSCD breaks in fp16" heading, so the reference never resolved in this file.
- L240 [wrong-value] The eval group pins transformers 5.26.0, not 5.22. It was already 5.24.1 at the record commit 3ee33730.
  - quote: ``transformers` 5.22 is now in the eval venv.`
  - evidence: pyproject.toml:149 `"transformers==5.26.0"` (eval group). `git show 3ee33730:pyproject.toml` has `"transformers==5.24.1"`. The pin moved to 5.26 in 1f0f4e63 (2026-12-05). No file under eval/ imports transformers (git grep 'import transformers\|from transformers' -- eval/ tools/ finds nothing).
- L156 [contradiction] The sentence, and the column header "Cosine vs torch fp32 (9.3k subset): min / p1", say every cosine is over the 9.3k subset. Two rows say "0.9998 (128 images)" and "0.9997 (128 images)", and they give no p1. The ONNX Runtime CUDA fp32 row gives no p1 either.
  - quote: `The cosine columns are over the 9.3k subset: each is the min and p1 of the cosine between a runtime's`
  - evidence: docs/eval/MODELS.md:159 (header), :164 `0.9998 (128 images)`, :165 `0.9997 (128 images)`, :163 `1.0000`.
- L156 [stale-commit-or-date] The doc says the 2026-10-30 cosines were computed by eval/compare_embeddings.py, but that script was first committed on 2026-11-28, four weeks after the measurement. At most it records the method afterwards. Nothing shows the figures were recomputed with it.
  - quote: ``emb_*.npy` and torch fp32's, row by row, computed by `eval/compare_embeddings.py A B` (the recorded method).`
  - evidence: `git log -- eval/compare_embeddings.py` has a single commit, 3ee33730 (2026-11-28), which also added this sentence to MODELS.md. The section heading dates the measurement 2026-10-30.
- L5 [contradiction] Some sections are not ordered newest first. Under "Model quality", "Synthetic edits, all models (2026-10-29)" comes after the 2026-10-28 entries. Under "Accelerators and a second model", "Why So400m loses precision on TensorRT (2026-10-31)" comes last, after the 2026-10-30 entries.
  - quote: `Newest entries first within each section.`
  - evidence: Headings at docs/eval/MODELS.md:22 (10-29), :46 (10-28), :75 (10-28), :94 (10-28), :113 (10-29), and :150 (10-30), :205 (10-30), :231 (10-30), :265 (10-31).
- L225 [broken-link] PLAN.md does not contain the phrase "roughly double GPU time". PLAN §9 decision 2 now records a different model (So400m/16 NaFlex at ~154 GPU hours), so the quoted PLAN estimate has nothing to resolve to.
  - quote: `PLAN's "roughly double GPU time" holds for B/16,`
  - evidence: `git grep -n -i "roughly double" -- docs/` matches only MODELS.md:225 (and an unrelated R-114 row in older review docs). `git log --all -S'roughly double'` shows the phrase only in docs/FINDINGS.md, docs/MODELS.md and REVIEW.md, never in PLAN.md. docs/plans/PLAN.md:416-423 is the current §9 decision 2.
- L224 [contradiction] The figures disagree with "stays within": 14 h (SSCD) + 26 h = ~40 GPU hours, which is more than the ~36 h (1.5 days) of decoding.
  - quote: `SigLIP 2 B/16 adds 26 GPU hours, so the GPU stays within the decode time (~40 h of ~36 h; about even).`
  - evidence: docs/eval/MODELS.md:166 (TensorRT fp16 SSCD, 14 GPU hours), :216 (B/16, 26 GPU hours), :223 (decoding ~1.5 days = 36 h).
- L227 [status-stale] This suggestion is superseded. PLAN §9 decision 2 records that the semantic model chosen on 2026-10-30 was SigLIP 2 So400m/16 NaFlex, not B/16, and that the choice is open again on runtime precision. PLAN decision 6 also says embeddings can no longer run in the import ("first pass"), because the import reads headers only. MODELS.md never mentions this, so it still reads as the current recommendation.
  - quote: `- **Suggested:** SigLIP 2 B/16 in the first pass (12 points above CLIP B/32, within the decode budget). Given`
  - evidence: docs/plans/PLAN.md:416-423 (decided So400m/16 NaFlex, ~154 GPU hours; "Needs correcting": runtime open again). docs/plans/PLAN.md:433-437 (decision 6: embeddings belong in a pass after the import). docs/plans/OPEN_ITEMS.md:17-22 ("Second model (So400m NaFlex): choose a runtime. Open.").
- L191 [status-stale] The text assumes the ingest/import pass decodes images and runs embeddings. PLAN now says the import reads headers only and no longer decodes, so embeddings and a second model belong in a pass after the import. Line 207 ("keywords and semantic search in the first pass") has the same out-of-date framing.
  - quote: `- **Consequence:** the GPU has ~2/3 of the ingest pass free. A second model in the first pass (PLAN §9`
  - evidence: docs/plans/PLAN.md:423 ("The import no longer decodes (§4)"), :433-437 (decision 6: "Since the import reads headers only (2026-11-17), embeddings can't join it"), :455-458 (design conclusion 5: decoding happens in the hashes, thumbnails and borders passes).
- L169 [wrong-value] 3.4× is the CUDA 12 ratio (1,390 / 410). The table now gives both stacks, and on the current CUDA 13 stack the ratio is 1,438 / 459 = 3.1×.
  - quote: `- **TensorRT fp16 is 3.4× torch fp16, with the same embeddings.**`
  - evidence: docs/eval/MODELS.md:162 (torch fp16 410 → 459), :166 (TensorRT 11 fp16 1,390 → 1,438).
- L222 [wrong-value] For CLIP ViT-B/32 the table gives 2,171 / 1,506 = 1.44×, below the stated lower bound of 1.5×. The other models are 1.56–1.81×.
  - quote: `- **TensorRT fp16 is safe for all of them** (cosine ≥ 0.9994), at 1.5–1.8× torch fp16.`
  - evidence: docs/eval/MODELS.md:214 (1,506 → 2,171), :215 (1,214 → 2,198 = 1.81×), :216 (448 → 741 = 1.65×), :217 (109 → 178 = 1.63×), :218 (78 → 122 = 1.56×).
- L295 [contradiction] The baseline here is 63 img/s, but the bullet just above gives the same configuration (ONNX Runtime CUDA fp16, So400m NaFlex, batch 64, alone on the GPU) as 61 img/s (319 hours). The doc does not say they are different runs, so the two baselines are ambiguous.
  - quote: `doesn't recognize. The GELU fusion alone: **63 → 84 img/s** (231 hours for 70M, level with torch fp16), with`
  - evidence: docs/eval/MODELS.md:288 ("ONNX Runtime CUDA fp16 61 img/s (319 hours)") vs :295 ("63 → 84 img/s").

**Owner decisions:**

- {"line":26,"question":"Should the record keep the old misspelled folder name `similiar_but_not_dups`, or add a note that the folder is now `similar_but_not_dups`?","context":"eval/common.py:144 now has NEGATIVES_DIR = \"similar_but_not_dups\", and docs/eval/TEST_SET.md:33 uses the new spelling. Commit c21619b4 says \"Records (MODELS.md, VERIFIER.md) keep the name they were run with\", so the old spelling here is deliberate. Someone looking for the folder on disk will not find it under that name."}
- {"line":259,"quote":"","question":"The NaFlex conclusion says the B/16 fixed vs B/16 NaFlex vs So400m NaFlex choice \"can only be measured here\" with a text-query test, but PLAN §9 decision 2 records So400m/16 NaFlex as chosen on 2026-10-30. Should MODELS.md record that choice, and should it say the text-query test has not been run?","context":"docs/plans/PLAN.md:416-423 (decided, then reopened on runtime precision). docs/plans/OPEN_ITEMS.md:22 (\"The small text-query test (../eval/MODELS.md, NaFlex section) has not been run\"). No NaFlex, So400m-precision or ONNX Runtime optimizer script is committed under eval/ (git grep -i naflex -- eval/ finds nothing), so the NaFlex and So400m sections cannot be reproduced from the tree."}
- {"line":3,"question":"Should the record say that the eval loaders now read pinned weights, which may not be the weight revisions the DINOv2, CLIP and SigLIP figures were measured with?","context":"After the record commit, e8b2db6e and 8054bcc3 changed eval/models.py (`_timm`, `_open_clip`) and eval/bench_semantic.py to load verified pinned copies through eval/weights.py. The e8b2db6e message says: \"the eval has not been rerun, and the newest commits may not be the ones behind the reported figures.\" The doc's content is unchanged since 3ee33730, apart from the header itself."}

## VERIFIER.md 1-497

agent ae998f97dd026c634

**Summary:** Most of the record is still accurate: the code constants, flags and defaults it cites (MIN_WORK_SIDE 512, CANVAS_SIDE 512, REVERSE_COLOR_GAIN 2, MIRROR_SKIP_INLIERS 200, --max-noise 0.06, --strong-inliers 0, --workers 8, --loaders 4, --disk-runtime trt, --rotations, shortcut 22/0.95, the 0.0005 speck floor) match the tree, and the commits it cites exist. The problems are cross-references and locations: two "at the end of this file" pointers, a missing "Pending" section, "synthetic retrieval test below", the option defaults and the LANCZOS resize now living in verify_common.py, the dangling U-028 ID, the untracked profile_verify, an ambiguous "HEAD", the "newest first" ordering claim, a stale rotations status, and one inconsistent SIFT baseline count.

- L165 [contradiction] The section "Verifier after the resampling fix" is the first section of the file (line 7), not at the end. Line 48 of the same file correctly says "at the top of this file".
  - quote: `The post-fix re-run is in "Verifier after the resampling fix" at the end > of this file.`
  - evidence: docs/eval/VERIFIER.md:7 is the heading "## Verifier after the resampling fix (262004b, re-pick, 2026-11-08, subset)"; docs/eval/VERIFIER.md:48 says "... are in \"Verifier after the resampling fix\" at the top of this file".
- L334 [contradiction] Same wrong location: that section is at the top of the file (line 7).
  - quote: `The post-fix k-NN figures, on a 9,307-image subset, are in "Verifier > after the resampling fix" at the end of this file.`
  - evidence: docs/eval/VERIFIER.md:7 (section heading); docs/eval/VERIFIER.md:48 ("at the top of this file").
- L5 [contradiction] Under "Earlier verifier runs" the subsections run oldest first: 2026-10-28 (prototype, line 123), 2026-10-28 (match vs unrelated, line 162), 2026-10-29 (lines 197, 302, 331, 374), then 2026-10-30 (line 424). Only the top-level sections run newest first.
  - quote: `Newest entries first within each section.`
  - evidence: Headings at docs/eval/VERIFIER.md:123, 162, 197, 302, 331, 374, 424 carry the dates 10-28, 10-28, 10-29, 10-29, 10-29, 10-29, 10-30.
- L99 [broken-link] This file has no "Pending" section. That section was in the old FINDINGS.md, and the item now lives in docs/plans/OPEN_ITEMS.md.
  - quote: `learned decision could (see "duplicate vs variant" in Pending).`
  - evidence: rg 'duplicate vs variant' finds only docs/eval/VERIFIER.md:99 and docs/plans/OPEN_ITEMS.md:27 ("(Deferred) duplicate vs variant: learned decision on per-region features + face-focused comparison"). VERIFIER.md has no heading named Pending.
- L307 [renamed-or-moved] The synthetic retrieval test is not below in this file. It moved to MODELS.md ("Synthetic edits, all models") when FINDINGS.md was split up.
  - quote: `The same 300 images and edits as the synthetic retrieval test below;`
  - evidence: docs/eval/MODELS.md:113 "### Synthetic edits, all models (subset, 2026-10-29)" (300 random images, same 13 edits); VERIFIER.md has no retrieval test section.
- L37 [renamed-or-moved] The verifier's threshold options are no longer defined in eval/verify.py. Since ab93321a (2026-11-22), add_decision_args in eval/verify_common.py defines them, and verify.py calls it. The value 0.06 is unchanged.
  - quote: `Decision: `--max-noise` stays at 0.06 (the default in `eval/verify.py`).`
  - evidence: eval/verify_common.py:95 `parser.add_argument("--max-noise", type=float, default=0.06)`; eval/verify.py:622 `add_decision_args(parser)`; git log --diff-filter=A -- eval/verify_common.py -> ab93321a 2026-11-22.
- L108 [renamed-or-moved] The section opens with "`eval/verify.py` had two defects, both now fixed in the code", but the fixed resize is no longer in verify.py. work_image moved to eval/verify_common.py (ab93321a, 2026-11-22), and the LANCZOS call is there. The C-45 blur fix is still in verify.py.
  - quote: `It now uses `Image.Resampling.LANCZOS`.`
  - evidence: eval/verify_common.py:47 `im.resize(..., resample=Image.Resampling.LANCZOS)` inside work_image; eval/verify.py has no resize call (it imports work_image from verify_common, line 90). The blur fix is at eval/verify.py:485-486.
- L132 [broken-link] The ID U-028 is defined nowhere in the current tree. It came from docs/plans/CONSISTENCY_AUDIT.md, which was deleted in 9d167729 (2026-11-23), and CONSISTENCY_PROGRAM_PLAN.md does not carry it.
  - quote: `was removed 2026-11-21 (U-028)`
  - evidence: git grep U-028 at HEAD matches only docs/eval/VERIFIER.md; git grep at 22940ebc finds docs/plans/CONSISTENCY_AUDIT.md:1845 "### U-028 [medium] Verification thresholds written as percent and as fraction"; git log --diff-filter=D -- docs/plans/CONSISTENCY_AUDIT.md -> 9d167729.
- L355 [missing-path] No script or function named profile_verify exists in the repo, and none was ever tracked. The only mentions are this line and its source line in the old docs/FINDINGS.md, so a reader cannot rerun the profile from this name.
  - quote: `- **Cost (`profile_verify`, 200 pairs, RTX 2060):**`
  - evidence: git ls-files eval shows no profile_verify*; `git log --all -S profile_verify` lists only 88e780b8 (squash, where it appears only in docs/FINDINGS.md:765) and 95de8b7c (the FINDINGS split); no eval/*.py defines it.
- L10 [stale-commit-or-date] "HEAD" meant the tree at the time of the 2026-11-08 re-pick. Read today it names 96717839, and verify.py has changed many times since then (for example ab93321a, 94c4dec0, 3ee33730, 5054bb85, e8b2db6e). The post-fix tree is therefore ambiguous.
  - quote: `the pre-fix tree is 22ae0ff (`262004b^`), the post-fix tree is HEAD.`
  - evidence: git log 262004b..HEAD -- eval/verify.py eval/verify_common.py lists 856ce1b2 (2026-11-07) and 11 later commits up to e8b2db6e (2026-11-28); 22ae0ff == 262004b^ is confirmed by git rev-parse.
- L321 [status-stale] The third item (rotations) has also been addressed since. The 2026-10-30 section adds `--rotations 90|45` retries, which recover every rotated synthetic copy, and the code supports it (ROTATIONS in eval/verify_types.py, off by default). The status reads as if rotations are still undone.
  - quote: `- **Fixes needed** (the first two done, see "Verifier fixes and speed"):`
  - evidence: eval/verify_types.py:11 `ROTATIONS = {"none": (), "90": (...), "45": (...)}`; eval/verify_common.py:86-91 `--rotations` default "none"; VERIFIER.md:480-481 and 484-492 (rotation retries, 300/300).
- L494 [contradiction] Within this section the default DISK (TensorRT) gives 7 cross-group false matches (lines 438 and 487), not 5; 5 is the torch-DISK figure. The arithmetic also fails: 9 matches with 3 new ones means 6 are shared with DISK, which is impossible if DISK had only 5.
  - quote: `cross-group 9 false matches (5 with DISK; 3 new ones are weak, 37–73   inliers)`
  - evidence: docs/eval/VERIFIER.md:438 "Cross-group false matches | 5 / 4,632 | 7" (torch vs TensorRT DISK); :487 "the cross-group set with 45° retries has the same 7 matches"; :496 compares SIFT's time against DISK's TensorRT 177 s.

**Owner decisions:**

- {"line":494,"question":"Which DISK baseline was the SIFT cross-group run compared against: torch DISK (5) or TensorRT DISK (7)? And how many of SIFT's 9 false matches are new?","context":"The doc says '9 false matches (5 with DISK; 3 new ones)', which does not add up against either baseline. Only the raw run outputs in D:\\PhotoGallery can settle it, and this review could not read them."}
- {"line":135,"quote_context":"","question":"Should the record keep the old folder spelling `similiar_but_not_dups` (lines 135 and 417), or note the rename to `similar_but_not_dups`?","context":"c21619b4 renamed NEGATIVES_DIR to similar_but_not_dups (eval/common.py:144) and says that records keep the name they were run with. Not flagged as a finding, because the owner chose this on purpose. A one-line note would stop readers from searching for the old name."}

## 1bb039084.md 1-393

agent a1ee1d9f038c35056

**Summary:** Moderately stale. As a record of the 1bb0390 profile it still holds, but many current-code pointers were already stale at its 3ee33730 header or became stale after it. pending_in and its ATTACH were deleted, the job round moved to lane.rs, ThumbHash and PDQ left Analyzer::analyze, the vendored fast_image_resize path is gone, matches_reference_crate was renamed, the 81-folder comment was fixed, and facets became one statement. Two of the five candidate changes no longer apply.

- L3 [stale-commit-or-date] The header vouches for the content as of 3ee33730, but several current-code pointers were already stale at that commit. 3ee33730 itself deleted `pending_in`/`pending_sql` (RV-0095). The job's round had moved to lane.rs in 79e3010f (11-18). `matches_reference_crate` was replaced in a1ae97d3 (11-23). The 81-folders bench comment was fixed in 591fde15 (11-20). ThumbHash left the Analyzer in 5fcff8bb (11-17). More has changed since then: links split ae11be8c, verdict facets 650fc1d7.
  - quote: `> Record: content as of commit `3ee33730`, 2026-11-28.`
  - evidence: git show 3ee33730 | grep pending_in shows `-pub fn pending_in` and RV-0095 marked **Fixed**; git log -S'81 folders' -> 591fde15 2026-11-20; git log -S'fn matches_reference_crate' -> a1ae97d3 2026-11-23; git log -S'mod lane;' -> 79e3010f 2026-11-18
- L137 [status-stale] The bench comment was corrected to 80 folders in 591fde15 (2026-11-20), before the record date. Open question 3 (line 324) repeats the same stale point.
  - quote: `The bench comment saying 81 is stale.`
  - evidence: crates/bench/benches/ir/catalog.rs:2 reads "80 folders (the root holds no pictures, so it has no folder row)"; git log -S'81 folders' -> 591fde15 "Bench data: the synthetic catalog has 80 folders, not 81"
- L324 [status-stale] The comment was already corrected (591fde15).
  - quote: `3. **Folder count: resolved.** 80. The bench comment saying 81 needs correcting.`
  - evidence: crates/bench/benches/ir/catalog.rs:2 says 80 folders
- L158 [missing-symbol] `pending_in`, `pending_sql` and the whole ATTACH-based pending path were deleted in 3ee33730 (RV-0095). The `pending_thumbs` bench now calls `pg_thumbs::pending_work`. That function opens the cache through `ThumbCache::open` and drains `pending::work`'s feed page by page, with no ATTACH and no 128 MB cache_size. Lines 163 (`pending_sql`), 169 and 326-327 rest on the removed code too.
  - quote: `**Connection overhead: confirmed in code.** `pending_in` (`crates/thumbcache/src/lib.rs`) calls `Connection::open` on   every call, then `ATTACH`es the catalog and sets `PRAGMA cache_size = -131072`.`
  - evidence: git grep 'fn pending_in\|pending_sql' -- crates returns nothing; crates/bench/benches/ir/catalog.rs:173-185; crates/thumbs/src/lib.rs:385-398; git grep ATTACH -- crates/thumbs crates/thumbcache/src returns nothing
- L308 [missing-symbol] This candidate targets a function and an ATTACH that no longer exist. The production pending read (pg_thumbs pending::work) attaches nothing, so the candidate is moot. Open question 7 (lines 345-349, "The fix is not in the repo") also describes the removed path as current.
  - quote: `| Set the attached catalog's cache in `pending_in`      | `crates/thumbcache/src/lib.rs` (`pending_in`, after `ATTACH`): `PRAGMA cat.cache_size = -131072` |`
  - evidence: 3ee33730 removed `pub fn pending_in` (RV-0095 Fixed); no ATTACH in crates/thumbs or crates/thumbcache/src
- L326 [missing-symbol] The question is written in the present tense about a function deleted in 3ee33730.
  - quote: `5. **`pending_in` connection per call: resolved.** It opens a connection on every call, with an `ATTACH` and a 128 MB    cache setting, so the 3.5 M is structural.`
  - evidence: git show 3ee33730: `-pub fn pending_in(cache: &Path, catalog: &Path, height: ThumbHeight)`
- L147 [renamed-or-moved] The job's round is no longer in runner.rs; runner.rs has only `rounds()`. Since the per-drive lanes (79e3010f), a round is `round_with` in crates/library/src/lane.rs, on the connection the lane keeps between rounds. The behaviour still holds; the pointer is wrong.
  - quote: `the app keeps one connection   between rounds (`crates/library/src/runner.rs`, the job's `round`)`
  - evidence: crates/library/src/lane.rs:289-291 "One round: the passes in order, on the connection the lane keeps between rounds" (`pub(crate) fn round_with(&self, conn: &mut Option<Catalog>, ...)`); grep 'fn round' crates/library/src/runner.rs -> only `pub fn rounds` (line 376)
- L202 [missing-path] vendor/fast_image_resize does not exist in the tree. fast_image_resize is now a git [patch.crates-io] fork, darktorres/fast_image_resize at rev 32516f40. The path existed only at 1bb0390. Line 310 ("The vendored crate already caches them per axis") has the same problem.
  - quote: `The vendored `fast_image_resize` already caches the last key of each axis (`vendor/fast_image_resize/src/resizer.rs`,   `AxisCoefficients`; present at 1bb0390).`
  - evidence: git ls-files vendor -> only vendor/README.md; Cargo.toml:166 `fast_image_resize = { git = "https://github.com/darktorres/fast_image_resize", rev = "32516f40..." }`; git ls-tree 1bb0390 shows vendor/fast_image_resize/src/resizer.rs
- L204 [wrong-behavior] The Analyzer no longer computes ThumbHash, and `analyze_image` no longer decodes or resizes; it reads the header only. ThumbHash moved to the Placeholders pass in pg_render's Maker (5fcff8bb). PDQ moved to the Hashes pass (`hash_image` -> `image_hashes`, one `fit_within` to PDQ_SIDE). The two-resize eviction no longer happens in the Analyzer, and the import worker's Analyzer does no resize at all.
  - quote: `The real gap is in `analyze.rs`: one `Resizer` does the 512 px PDQ resize   (`analyze_image`) and then the 100 px ThumbHash resize (`thumbhash`). Each resize evicts the other's coefficients, so   neither hits the cache, on any image. Production keeps one `Analyzer` per import worker (`crates/import/src/lib.rs`), so   this applies to every image.`
  - evidence: crates/analysis/src/analyze.rs:1-3 ("no decoding. The pixel work ... is a pass of its own"), 186-206 (analyze_image header-only), 315-325 (image_hashes: one fit_within); crates/render/src/maker.rs:418-421 (thumbhash_of_image uses Maker's resizer); git log 5fcff8bb "Decode-free import: ThumbHash moves to a Placeholders pass after Thumbs"
- L306 [missing-symbol] There is no `thumbhash` function or ThumbHash path in analyze.rs any more. `Analyzer.resizer` only fits images for PDQ. The candidate's location and premise are gone. The "warm-worker resizer fix" in the summary table (line 36) is obsolete for the same reason.
  - quote: `| A separate `Resizer` for the ThumbHash path           | `crates/analysis/src/analyze.rs` (`Analyzer.resizer`, `thumbhash`)                               |`
  - evidence: grep thumbhash crates/analysis/src/analyze.rs -> none; Maker::thumbhash_of_image at crates/render/src/maker.rs:418
- L199 [missing-symbol] `matches_reference_crate` no longer exists: a1ae97d3 removed the pdqhash crate and replaced the test with `matches_reference_vectors`. pdq.rs now has four tests. Line 305 ("the 3 PDQ tests pass, including the reference-crate comparison") is stale in the same way.
  - quote: `three PDQ tests pass, including `columns_at_once_change_no_bit` and `matches_reference_crate`.`
  - evidence: crates/analysis/src/pdq.rs tests: columns_at_once_change_no_bit (361), matches_reference_vectors (500), dihedral_matches_transformed_pixels (511), the_kept_orientations_and_their_transposes_are_the_eight_variants (543); git log -S'fn matches_reference_crate' -> a1ae97d3 "pdqhash is gone, and the PDQ reference vectors are recorded"
- L200 [status-stale] The working tree is clean, and pdq.rs has been committed several times since (e.g. c87ae3fd, a1ae97d3). No uncommitted edits are pending.
  - quote: `The working tree has uncommitted cast-only edits to   that file, so a change must merge with them.`
  - evidence: git status: clean at 96717839; git log -- crates/analysis/src/pdq.rs -> c87ae3fd 2026-11-23, 8e96dbd4, a1ae97d3
- L288 [wrong-behavior] bench_data.py runs no pass: it only copies an existing catalog with VACUUM INTO and slims the cache. Scan, import and thumbnails are run beforehand by pg-driver, as bench_data.py's docstring shows (`pg-driver run ... --passes ...`). The borders pass therefore belongs in that pg-driver run. Line 292 ("`bench_data.py` does not run the borders pass yet") has the same problem.
  - quote: `Borders: run the borders pass when building the bench layout (`tools/profiling/bench_data.py`)`
  - evidence: tools/profiling/bench_data.py:1-37 (docstring), 183-190 (VACUUM INTO + slim_cache only); crates/driver/src/main.rs:513 `"borders" => PassKind::Borders`
- L381 [missing-path] That scratchpad directory no longer exists, so the saved patch cannot be found.
  - quote: ``C:\Users\Torres\AppData\Local\Temp\claude\2c16f13ff155207f\76d61385-1f9f-4f5c-8cb6-3818a0522b72\scratchpad\synthetic_library_fixture.patch``
  - evidence: Glob on C:\Users\Torres\AppData\Local\Temp\claude\2c16f13ff155207f\76d61385-...\scratchpad -> "Directory does not exist"
- L307 [wrong-behavior] The statement shapes have changed. `facets` is now a single grouped statement, with no separate count statement. The `pending_import` bench now drains `Catalog::import_cursor` page by page through cursors.rs, whose probes already use `prepare_cached`. Only `list_grid` still prepares its count (query_row) and grid (tx.prepare) fresh on each call. Line 239 ("Several statements are prepared fresh on every call (`list_grid`, `facets`, `pending_import`)") has the same problem.
  - quote: `| `prepare_cached` for the count and pending statements | `crates/catalog` (`list_grid`, `facets`, `pending_import`)                                       |`
  - evidence: crates/catalog/src/browse/read/facets.rs:55-60 (one `conn.prepare`); crates/catalog/src/browse/read/grid.rs:200-238; crates/bench/benches/ir/catalog.rs:157-171 (import_cursor, PAGE_ROWS); crates/catalog/src/cursors.rs:561,585 (prepare_cached)
- L56 [wrong-behavior] `border_class!` is still `(bordered AND EXISTS …)`, so the guard was not applied. But facets no longer runs a separate borders statement that sums `border_class!` as a value (BORDER_SUMS at 1bb0390). It now runs one grouped statement, in which each border term is `coalesce(sum(CASE WHEN (cond) AND <border_class> THEN 1 ELSE 0 END), 0)` (`border_counts`). There the AND is evaluated as a CASE WHEN condition rather than as a value. So the 44% borders-statement split and the value-context premise (line 69) describe the profiled code, not the current SQL. Whether the guard still saves anything is not measured.
  - quote: `**Suggestion:** in `crates/query/src/lib.rs`, guard each `border_class!` EXISTS so it only runs when the bordered test   holds, e.g. `CASE WHEN <bordered!()> THEN EXISTS(…) ELSE 0 END`.`
  - evidence: crates/query/src/lib.rs:67-78 (border_class! unchanged), 163-167 (border_counts wraps in CASE WHEN); crates/catalog/src/browse/read/facets.rs:41-58; git show 1bb0390:crates/catalog/src/browse/read/facets.rs (separate BORDER_SUMS statement)
- L225 [renamed-or-moved] `Analyzer::analyze` now decodes nothing. `MinSize::Sides(DECODE_MIN_LONG, DECODE_MIN_SHORT)` (512, 320) is now used by the Hashes pass's `hash_decoded` (`Analyzer::hash_image`). The current `analyze_jpeg.sample` bench therefore measures a header-only analysis, not this decode.
  - quote: `The   `analyze` path uses `MinSize::Sides(512, 320)`, which gives a 1/2 scale and a 640×509 decode.`
  - evidence: crates/analysis/src/analyze.rs:186-206 (analyze_image: Meta::read + decoder.dimensions), 211-221 (hash_decoded uses MinSize::Sides); crates/model/src/analysis.rs:169-171 (512, 320)

**Owner decisions:**

- {"line":300,"question":"Should the 'Candidate code changes' table be pruned to the candidates that still apply to current code (the PDQ row pass in pdq.rs's box_1d, the border guard, list_grid prepare_cached), with the removed-code rows (pending_in cache, Analyzer ThumbHash Resizer) dropped or marked moot?","context":"The doc is a 1bb0390 snapshot, but this table presents current file locations. Two rows point at code removed before the record date (3ee33730 deleted pending_in; 5fcff8bb moved ThumbHash out of the Analyzer). box_1d still uses take/skip iterator adapters (pdq.rs:148-164), so the PDQ candidate is still open."}
- {"line":27,"question":"Is the border-guard measurement (−18.2 M Ir) worth re-running on the current single-statement facets before anyone acts on it?","context":"facets.rs now evaluates each border_class! inside CASE WHEN within one grouped scan (border_counts). baseline.json's facets.all is 47.3 M at 914c44c, against 93.26 M here. The premise that EXISTS runs in a value context may no longer hold."}
- {"line":185,"question":"Should the per_file::analyze_jpeg section say that the bench of the same name now measures a header-only analysis, so its Ir split (decode, PDQ, resize, ThumbHash) maps to the Hashes and Placeholders passes rather than to this bench?","context":"crates/bench/benches/ir/linux.rs:50-54 still benches Analyzer::analyze, which since 5fcff8bb does no decode or hashing (analyze.rs:1-3, 186-206). A reader comparing bench names would otherwise misread the numbers."}

## BACKGROUND_JOB_AUDIT_FIXES.md 1-201

agent aff40856ea387a888

**Summary:** The open items are still mostly open in the code: crop's index lookups and Class::Other, D8, the driver's discarded sweep outcome, the typed-error test, and the partial-pairing, malformed-row and two-halves tests. But almost every line cite has drifted and several test paths have moved. Some claims are now wrong: the cache-store test does assert RoundFailed is absent, the 15 s drive probe and the single removals job are gone, a placeholders pass test and a merge differential test exist, and the Schema section's claim that leases, roots and scans are unchanged is false.

- L5 [contradiction] The Built notes are dated 2026-11-25 and come from b33cf639, which is an ancestor of 3ee33730 (2026-11-28). They describe work from before the record commit, not after it.
  - quote: `The Built notes below say what was built after that commit.`
  - evidence: `git merge-base --is-ancestor b33cf639 3ee33730` succeeds. b33cf639 (2026-11-25) added the line "Built (2026-11-25), sections 2–10" to this doc.
- L6 [stale-commit-or-date] The prune was committed as 7c8d1328, whose parent is 601fbbf4, not 5e5d0da9. 5e5d0da9 is two commits earlier (2026-11-30 23:55).
  - quote: `**Pruned 2026-12-01 (HEAD `5e5d0da9`).**`
  - evidence: `git log -3 7c8d1328` gives 7c8d1328 (prune) <- 601fbbf4 <- 5e5d0da9.
- L4 [other] Nothing in this doc describes the writer's 30 s offline recheck. The only stale timer here is the 15 s drive probe at line 149. The 30 s timer this doc does name (the removal recheck) still exists (REMOVAL_RECHECK, coordinator.rs:474).
  - quote: `the 15 s place TTL (`PLACE_TTL`) and the writer's 30 s offline recheck described here are gone (steps 12 and 13).`
  - evidence: grep of the doc finds no writer recheck. f8fa1291 added this pointer to five records at once.
- L18 [wrong-behavior] A fourth variant, `OutOfSpace { space, pairing: Box<Pairing> }`, now carries the committed pairing as well. `Refused` and `Busy` carry none.
  - quote: ``ScanError` is `Removed`, `LeaseLost` and `Failed` with fields, each carrying the committed pairing (boxed).`
  - evidence: crates/scan/src/error.rs:71-116; `ScanError::pairing` at :129-137 matches Removed, LeaseLost, Failed and OutOfSpace.
- L28 [status-stale] The coordinator's tests now have a harness that spawns real lanes (`Job::new`, coordinator.rs:2669-2731, from the volume-offline step 6 tests). Requests go through `request_scans` -> `route_scans` with a live lane, so 'it needs a spawned lane' no longer blocks the test.
  - quote: `Not added: a `route_scans` unit test (it needs a spawned lane)`
  - evidence: crates/library/src/coordinator.rs:2795-3008, e.g. `a_re_pushed_scan_asks_for_no_probe_and_is_routed_when_its_root_returns` (:2822) asserts that a waiting scan is routed to the lane.
- L48 [wrong-value] Line cites have drifted. The backoff is `failure_backoff` at lane.rs:52-57 (through `pg_platform::backoff::Backoff::default`), and the wait that uses it is at lane.rs:164-170. BUSY_RETRY is still lane.rs:28.
  - quote: `(`lane.rs:58-62`, `:118-128`). The busy   retry (5 s, `lane.rs:28`)`
  - evidence: crates/library/src/lane.rs:52-57, 164-170; crates/platform/src/backoff.rs:31-36 (5 s base, 60 s cap).
- L50 [wrong-behavior] A Done round clears only its own lane's failure. The `RoundFailed` notice is resolved only when no lane has a failed round left. A round whose pass said its own failure (`RoundEnd::Said`) neither posts nor clears. The cite has also moved.
  - quote: `A Done round clears `RoundFailed`. A preempted round does not touch it (`lane.rs:151-161`).`
  - evidence: crates/library/src/tally.rs:103-131 (`state.rounds.remove(&lane); if state.rounds.is_empty() { resolve(Op::Round) }`); lane.rs:222-247.
- L51 [wrong-value] `wake_all` now takes a cause tag, `wake_all(stop, by)`. `Runner::wake` calls `wake_all(true, "wake")` at runner.rs:257-259.
  - quote: ``Runner::wake()` calls `wake_all(true)`, which stops every lane's round (`runner.rs:236-238`).`
  - evidence: crates/library/src/runner.rs:257-259; crates/library/src/coordinator.rs:738.
- L52 [wrong-behavior] There is no single removals job. The lanes are parked when the removal begins (`park_removal`, called from app/src/library.rs:768). The hide job (`hide_removals`) then parks and waits for the lanes, hides the folder (`hide_pages`) and releases the park. A separate delete job (`delete_removals`) deletes the hidden folders' files. The cites have moved.
  - quote: `The removals job parks   those volumes' lanes, hides the folder in batches, releases the park, then deletes (`coordinator.rs:913` hide,   `:946` delete, `hide_marker` at `:1116`).`
  - evidence: crates/library/src/coordinator.rs:1403-1414 (park_removal), 1931 (hide_removals), 1971 (delete_removals), 2161-2212 (hide_marker / hide_marker_in).
- L55 [wrong-value] SCAN_LEASE_SECS (60) is now at types.rs:152.
  - quote: `(`SCAN_LEASE_SECS`, `catalog/src/types.rs:134`)`
  - evidence: crates/catalog/src/types.rs:152 `pub const SCAN_LEASE_SECS: i64 = 60;`
- L65 [status-stale] A Qt kit is now configured. `PG_QT_DIR` comes from `.env` and `just doctor` checks it. `just lint`, which this doc's own Verification section requires, depends on the `_qt` recipe. 'No Qt kit' is therefore no longer why the manual checks were not run.
  - quote: `No Qt kit is set up here, so the app itself has not been run.`
  - evidence: crates/README.md:257,277 (the kit `PG_QT_DIR` in `.env` names); justfile:172 `lint: _qt _lint-tools && lint-qml`; crates/desktop-shared/build.rs:32.
- L74 [wrong-value] `route_scans` is now at coordinator.rs:1582. No test calls it directly, but the coordinator tests at :2795-3008 exercise it through `request_scans` with spawned lanes. None of them checks the specific case of a request taken after its root's add.
  - quote: `No test calls   `route_scans` (`library/src/coordinator.rs:812`).`
  - evidence: crates/library/src/coordinator.rs:960 (only call), 1582 (definition), 2822-2842 (routed-when-root-returns test).
- L76 [wrong-value] The test is now at runner.rs:922. It still adds the root from the `on_pop` hook (:932).
  - quote: ``a_root_added_while_the_scans_pass_walks_another_is_walked` (`library/src/runner.rs:712`)`
  - evidence: crates/library/src/runner.rs:922, 932.
- L86 [renamed-or-moved] The test moved to crates/scan/src/tests.rs:884. It now also asserts that a fresh walk of the root is not refused (tests.rs:899-900). It still does not assert that the job walks the root again after the busy retry.
  - quote: ``a_walk_whose_lease_was_taken_ends_with_an_error` (`scan/src/lib.rs:2485`) asserts   `LeaseLost`. It does not assert that the root is walked again after the busy retry.`
  - evidence: crates/scan/src/tests.rs:884-901.
- L95 [wrong-value] The test is now at writers.rs:3551.
  - quote: ``a_malformed_blob_is_left_out_of_the_load_and_analysed_again` (`catalog/src/writers.rs:2397`)`
  - evidence: crates/catalog/src/writers.rs:3551.
- L103 [wrong-value] `Changing` is now at pipeline.rs:3476. Its test, `a_whole_read_whose_length_changed_is_a_changed_read`, is at :3515.
  - quote: `The length check's unit test uses a synthetic `Changing` source (`jobs/src/pipeline.rs:2045`).`
  - evidence: crates/jobs/src/pipeline.rs:3476-3521.
- L110 [wrong-value] Line 191 is now `a_pair_made_while_its_volume_was_away_is_there_when_a_rebind_finds_it_by_file_id`. The turned-photo test is at :211.
  - quote: `The nearest test,   `library/tests/pairs.rs:191`, is about pairs made while the photo is turned.`
  - evidence: crates/library/tests/pairs.rs:191, 211.
- L116 [wrong-value] The index lookups (`jobs.get(i)`, `done.get_mut(i)`) are now at crop/src/lib.rs:459, 466, 747 and 754. The claim itself still holds.
  - quote: `Crop still indexes its items (`crop/src/lib.rs:222, 226, 382, 386`).`
  - evidence: crates/crop/src/lib.rs:459, 466, 747, 754.
- L118 [wrong-value] The mapping is now the `From<Error> for Failed` impl at crop/src/lib.rs:168-175 (`other => Failed::new(Class::Other, other)` at :173). The claim still holds.
  - quote: `Crop's `pipeline::run` maps every non-`Pass` error to `Class::Other` (`crop/src/lib.rs:72-73, 214`).`
  - evidence: crates/crop/src/lib.rs:168-175.
- L120 [missing-symbol] There is no free function `thumbcache::is_value`. `is_value` is a method on the cache's `Error` (thumbcache/src/error.rs:49). The read path that calls `forget(file_id)` on it is at thumbcache/src/lib.rs:290-299. The bad-height path at :304-310 also calls `forget(file_id)`.
  - quote: ``thumbcache::is_value`   (`thumbcache/src/lib.rs:222-227`) calls `forget(file_id)`.`
  - evidence: crates/thumbcache/src/error.rs:49; crates/thumbcache/src/lib.rs:290-299, 304-310.
- L122 [wrong-value] `let _finished` is now at driver/src/lib.rs:260. The claim still holds.
  - quote: `(`crates/driver/src/lib.rs:256`, `let _finished`)`
  - evidence: crates/driver/src/lib.rs:258-260.
- L125 [status-stale] `pending_work` is now at thumbs/src/lib.rs:385. Since 8689275a (2026-12-01, after the prune) a differential test, `the_walk_and_the_changes_are_todays_merge_at_any_page_size`, checks the walk and the changes feed against `merge_oracle`, an in-test reimplementation of the merge. The oracle is not the replaced `ThumbCache::pending` list.
  - quote: `the bench calls   `pg_thumbs::pending_work` (`thumbs/src/lib.rs:275`). No test checks the streamed merge against an earlier list.`
  - evidence: crates/thumbs/src/lib.rs:385; crates/thumbs/src/pending.rs:1128-1191; `git log -S'fn merge_oracle'` -> 8689275a.
- L127 [wrong-value] The test is now at pipeline.rs:3268. It still asserts only the text (:3286).
  - quote: ``a_failed_init_fails_the_pass` (`jobs/src/pipeline.rs:1823`) still asserts only the error's text.`
  - evidence: crates/jobs/src/pipeline.rs:3268-3287.
- L130 [wrong-behavior] The test (`a_thumbnail_cache_error_is_said_and_the_round_goes_on`, now runner.rs:637-654) asserts that `RoundFailed` is absent (:652). It also asserts that the round counts as failed for the backoff (`ran.said`, :646). Only the lane's retry after the backoff is untested. The assertion was already present at the prune commit 7c8d1328.
  - quote: `The existing test in     `library/src/runner.rs:548-563` does not assert that `RoundFailed` is absent, or that the lane retries after the     backoff.`
  - evidence: crates/library/src/runner.rs:646, 652; `git show 7c8d1328:crates/library/src/runner.rs` has the same assertion.
- L133 [wrong-value] The viewer test is now at app/src/images.rs:646-670 (`a_cache_that_cannot_be_read_falls_back_to_the_file_and_is_posted_once`). The claim that it is the only `CacheNotRead` test still holds.
  - quote: ``CacheNotRead` is tested only through the viewer's `break_reads` (`app/src/images.rs:605-616`)`
  - evidence: crates/app/src/images.rs:647, 660; `break_reads` has no other caller.
- L135 [wrong-value] The maker-start test, `a_maker_that_cant_start_is_the_passes_render_error`, is now at thumbs/src/lib.rs:1348.
  - quote: `Maker startup: the classification is tested (`thumbs/src/lib.rs:864-879`).`
  - evidence: crates/thumbs/src/lib.rs:1348.
- L136 [contradiction] A placeholders pass test exists: `placeholders_follow_the_thumbnails_and_an_undecodable_file_owes_none` (thumbs/src/lib.rs:1442, added 5fcff8bb, 2026-11-17). It runs `placeholders::run_while`. Listing 'a placeholders pass test' as not written at all is wrong unless a failure-path test is meant.
  - quote: `a placeholders pass     test;`
  - evidence: crates/thumbs/src/lib.rs:1442-1484; `git log -S'fn placeholders_follow_the_thumbnails_and_an_undecodable_file_owes_none'` -> 5fcff8bb.
- L148 [status-stale] The 15 s drive probe (`PLACE_TTL`) was removed in ecdce67b (volume-offline step 12). The busy retry and the failure backoff are lane timers (lane.rs:28, 52-57), not the coordinator's. The 30 s removal recheck now drives the separate hide and delete jobs. The 5 s figure is the probe deadline (`PROBE_DEADLINE`), not a periodic probe, and a broken answer re-probes on the shared backoff. The 15 s failure retry is at coordinator.rs:55. Timers added since and not listed: `UPGRADE_RECHECK` (30 s) and the keys-lease wait (`KEYS_RECHECK` 100 ms).
  - quote: `The coordinator's timers are the busy retry, the failure backoff, the   30 s removal recheck, the 5 s and 15 s drive probes, and a 15 s failure retry (`coordinator.rs:52`).`
  - evidence: ecdce67b ('PLACE_TTL (15 s) is gone'); crates/library/src/coordinator.rs:51, 55, 156, 474, 478, 1811; lane.rs:28, 52-57.
- L155 [broken-link] Section 1's measurement text (the Python prototype and the per-row trigger analysis) was removed by the prune in 7c8d1328. Section 1 now holds only the manual checks, so this reference points at nothing.
  - quote: `**A bulk hide that skips the trigger's per-row body**: measured on the real code in section 1, and not faster.`
  - evidence: `git show 7c8d1328^:docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md` lines 93-115 had the measurement; the current section 1 (lines 58-67) does not.
- L161 [wrong-behavior] Since 3ee33730, `scan_leases` has gained `volume` and `kind` (the upgrade's lease). `roots` and `scans` are keyed by `folder_id` instead of a path BLOB. `folder_failures` uses `folder_id` instead of `path`/`path_key`. Many more tables and triggers were added (links, directories, hash_runs, counts, verdicts, fixes, write_parked_roots/folders), along with migrations v2-v4. Only `file_failures` is unchanged.
  - quote: `The leases, roots, scans and failure tables are unchanged.`
  - evidence: `git show 3ee33730:crates/catalog/src/baseline.sql` vs HEAD for CREATE TABLE scan_leases/roots/scans/folder_failures; `git diff --stat 3ee33730 HEAD -- crates/catalog/src/baseline.sql` (901 lines changed); crates/catalog/src/migrations/v2-v4.
- L188 [wrong-behavior] `PG_QT_DIR` is read from `.env` (pg_env / build.rs), not taken from PATH. The project's convention is plain cargo with no PATH changes. The package names are hyphenated (`pg-jobs`, ...), so `cargo test -p pg_jobs` would not name a package.
  - quote: `Native PowerShell build with `PG_QT_DIR` on `PATH`; `cargo test` for `pg_jobs`, `pg_library`, `pg_catalog`, `pg_scan`,   `pg_import`, `pg_analysis`, `pg_thumbs`, `pg_writeback``
  - evidence: crates/README.md:257, 277; crates/desktop-shared/build.rs:32, 126; crates/*/Cargo.toml `name = "pg-jobs"` etc.

**Owner decisions:**

- {"line":161,"question":"Goal 6 ('No schema change') is now far from met, since the schema was heavily reworked by the bounded-memory, links and volume work. Should the goal be dropped, reworded as 'no schema change from this plan's fixes', or kept?","context":"The Schema section left this to the owner when only files_log had been added. Since then the leases, roots, scans and folder-failure tables changed too, along with migrations v2-v4 (crates/catalog/src/baseline.sql, schema.rs)."}
- {"line":125,"question":"Does the differential test against `merge_oracle` (thumbs/src/pending.rs:1166) close the item 'Write that test against the pending list it replaced, or drop the claim'? Or is a check against the old `ThumbCache::pending` list still wanted?","context":"The oracle reimplements the merge inside the test. The replaced list (`ThumbCache::pending`) no longer exists, so a test against it cannot be written as worded."}
- {"line":73,"question":"Should the open `route_scans` item be written with the coordinator's `Job` harness (coordinator.rs:2669), which now spawns lanes? Or is it covered enough by `a_re_pushed_scan_asks_for_no_probe_and_is_routed_when_its_root_returns`?","context":"The Built note said the test was not added because it needs a spawned lane. The volume-offline step 6 tests (36eab3f4) added such a harness, but none of its tests takes a request after its root's add."}
- {"line":149,"question":"f8fa1291 left this record's stale lines 'as recorded' and added a pointer under the header. Should line 149's timer list be corrected in place, or kept as recorded with only the pointer?","context":"The pointer names the 15 s place TTL and the writer's recheck. The body at line 149 still lists '15 s drive probes', and the coordinator now has timers the list leaves out (UPGRADE_RECHECK)."}
- {"line":120,"question":"D8 is unchanged: the code still calls `forget(file_id)`, not `forget_height`, on a value error. Which is intended?","context":"crates/thumbcache/src/lib.rs:290-310; `forget_height` exists at :445. The doc asks the owner to decide, and the code has not answered it."}

## CODEBASE_REVIEW_VALIDATION.md 1-28

agent ac7d1049153c7b836

**Summary:** I read all 28 lines. The page is moderately stale. RV-0529 is the worst row: the 2026-12-03 files/links split renamed and moved its triggers, and the code now prunes `files_log`, which contradicts the "never pruned" decision. The Record header no longer matches the content, which was edited in five later commits. Several Evidence and Reason cells read as current but describe code from before the fixes. The other rows' Still-to-do items (baseline re-records, eval rerun, web routes) are still undone in the tree.

- L25 [contradiction] The code now prunes files_log. Commit 8689275a (2026-12-01) added the pruning and bfed06e8 extended it: `Catalog::prune_files_log` with `LOG_KEEP` (1,000,000) and `LOG_PRUNED_TO` (512,000) runs after each Scans pass, and a `log_horizon` meta seed tells a client its number is too old.
  - quote: `Decided 2026-11-29: the log is never pruned.`
  - evidence: crates/catalog/src/lifecycle.rs:546-559 (`LOG_KEEP`, `prune_files_log`); crates/catalog/src/baseline.sql:406-409 ("Pruned at the end of each Scans pass once it holds more than `LOG_KEEP` rows ... (`lifecycle::prune_files_log`, plan §3.7)"); baseline.sql:1185 seeds `log_horizon`; docs/plans/BOUNDED_MEMORY_PLAN.md:227 marks 3.7 Housekeeping as Built. `git log -S prune_files_log` gives 8689275a, dated 2026-12-01.
- L25 [renamed-or-moved] The files/links split (ae11be8c, 2026-12-03) renamed and moved both triggers. `files_removed_log` no longer exists. Removals are now logged by `links_removed_log` (AFTER DELETE ON links), and renames by `links_listing_changed`. `files_listing_changed` now covers only `created` and `kind`. The log column is `link_id`, not a file id.
  - quote: ``files_log` for removals and renames is in `baseline.sql` (`files_removed_log`, and the rename in `files_listing_changed`)`
  - evidence: crates/catalog/src/baseline.sql:744-749 (`files_listing_changed` AFTER UPDATE OF created, kind ON files); :753-762 (`links_listing_changed` inserts 'renamed' into files_log); :765-769 (`links_removed_log`); crates/catalog/src/schema.rs:510-516 maps `links_removed_log` to `a_removal_and_a_rename_are_logged`. `git grep files_removed_log` finds nothing. `git log -S links_removed_log` gives ae11be8c.
- L25 [wrong-behavior] The list of stamps is incomplete. The name, folder/mid, ext and missing stamps now live in `links_listing_changed`, which stamps `links.changed`, not `files.changed`. The test also covers `links_listing_changed`.
  - quote: `the listing stamps are in `baseline.sql` (`files_listing_changed`, `analysis_listing_changed`) with a test (`each_listed_column_stamps_its_file`)`
  - evidence: crates/catalog/src/baseline.sql:751-758 (`links_listing_changed` AFTER UPDATE OF name, folder_id, mid, ext, missing ON links; UPDATE links SET changed); crates/catalog/src/schema.rs:510-511 (`files_listing_changed` and `links_listing_changed` both map to `each_listed_column_stamps_its_file`).
- L3 [stale-commit-or-date] The record header names the reduction commit, but the page was edited in five later commits: e8b2db6e, 7b398a58, 8054bcc3, 44f93756 and 1ee87e84 (2026-12-07). It also contains statements dated 2026-11-29 ("Decided 2026-11-29", "Checked 2026-11-29"). The header therefore does not vouch for the content it heads. Line 7's "as of 2026-11-28" has the same problem.
  - quote: `> Record: content as of commit `9ef787c0`, 2026-11-28.`
  - evidence: `git log --format='%h %ad %s' 9ef787c0^..HEAD -- docs/plans/CODEBASE_REVIEW_VALIDATION.md` lists 1ee87e84 (2026-12-07), 44f93756, 8054bcc3, 7b398a58 and e8b2db6e after 9ef787c0. `git diff 9ef787c0 HEAD` shows rows RV-0386, RV-0664, RV-0870 and RV-0960 removed and RV-0019, RV-0529, RV-0532 and RV-0936 rewritten.
- L26 [wrong-behavior] `file_rewritten` does not always leave the analysis stale. After a metadata-only write with a known previous state, the analysis follows the file to its new size, mtime and content generation, and it takes the new BLAKE3 unless hashes are owed. Only a pixel change, or an unknown previous state, leaves it stale. In addition, since the files/links split the scanner writes the link's size and mtime, and the file takes them through the `links_file_*` triggers. The key-builder condition should also name `content_gen`.
  - quote: `Checked 2026-11-29: the write path and external edits already leave the analysis stale (`file_rewritten` in `crates/catalog/src/queue.rs`; the scanner moves the file's size and mtime), and the import rehashes it.`
  - evidence: crates/catalog/src/queue.rs:508-546 (doc comment: "After a metadata-only change ... an analysis made from exactly those bytes stays valid and follows the file ... After a pixel change ... it is left stale"; the UPDATE sets size, mtime, content_gen and file_hash); crates/catalog/src/baseline.sql:771-779 (`links_file_*` triggers set files.size/mtime from present links).
- L17 [status-stale] The Reason column (and the row's Evidence, "models.py:38-58 pins SSCD only; :157-182 ... fetch unpinned") describes the code before the fix in e8b2db6e. models.py:158-167 and :181-187 now load timm and open_clip from `weights.fetch_verified` / `weights.open_clip_path`. Read as current, the sentence is wrong. It also contradicts the row's own Needs column.
  - quote: `eval/models.py:159 and :177 load timm and open\_clip pretrained weights with no hash check. SSCD is pinned with SHA-256 (models.py:39-56), as the finding says.`
  - evidence: eval/models.py:158 ("The pinned, verified copy (weights.py)"), :164-167, :185-187; eval/weights.py:138-160; bench_semantic.py:43-45; verify.py:155-159; accel.py:272-274; ann/run.py:232-234 all use weights.py.
- L25 [wrong-value] The evidence describes the schema as it was at validation, not now. baseline.sql now has 79 CREATE TRIGGER statements, and the change-feed triggers sit at lines 734-769, not 313-492. Read as current, the figure is wrong.
  - quote: `**Evidence:** baseline.sql:313-492 has 30 triggers; no `files_added`/`files_changed``
  - evidence: `git grep -c "CREATE TRIGGER" -- crates/catalog/src/baseline.sql` gives 79; baseline.sql:736-769.
- L24 [missing-symbol] `FakeListing` and `SyntheticTree` no longer exist. Both were replaced by `scan::fake::TreeListing`, which is what the row's own Needs column says. Since 3657f63f, crates/scan/src/lib.rs holds only declarations. The Evidence reads as a description of the current code.
  - quote: `**Evidence:** scan/src/lib.rs:1487-1630 (`FakeListing`) and synthetic.rs:29-130 (`SyntheticTree`) implement the same trait over a tree.`
  - evidence: `git grep -n "FakeListing\|SyntheticTree" -- crates` finds nothing; crates/scan/src/fake.rs:49 `pub struct TreeListing`; crates/scan/src/synthetic.rs:16 `pub fn generate(...) -> TreeListing`; commit 3657f63f "the crate roots hold only declarations and re-exports".
- L28 [status-stale] After bd496a41, `slim_cache` copies every table in the source schema except `data`, so it no longer copies five tables. The row's own Needs text says so, but the Evidence reads as current. The `checkpoints` table is also now at thumbcache schema.rs:80, not :55-61.
  - quote: `**Evidence:** bench_data.py:4, 93 copy five tables`
  - evidence: tools/profiling/bench_data.py:78-98 (`slim_cache` selects every table from sqlite_schema except 'data'); tools/test_bench_data.py:43 `test_every_table_but_the_jpegs_is_copied`; crates/thumbcache/src/schema.rs:80 `CREATE TABLE checkpoints(`.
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

- L1186 [renamed-or-moved] crates/desktop/src/library.rs no longer exists; the desktop app was split into area crates and the library bridge moved.
  - quote: ``crates/desktop/src/library.rs` (the Full rescan action)`
  - evidence: git log -1 -- crates/desktop/src/library.rs -> 1aa9ab10 'Split the desktop app into area crates'; the stat shows crates/{desktop => desktop-library}/src/library.rs. The rescan actions are at crates/desktop-library/src/library.rs:496 (rescan) and :515 (rescan_root).
- L1184 [wrong-value] order.rs is not new: it has existed since 8689275a and holds folder_key/file_key/SortedSink (row 3.1.1 Built). Meanwhile crates/platform/src/usn.rs and token.rs have never existed but are listed without '(new)'.
  - quote: ``crates/scan/src/{lib.rs, sink.rs (new), order.rs (new), journal.rs (new)}`, `crates/platform/src/{dir.rs, usn.rs, token.rs}``
  - evidence: git log -- crates/scan/src/order.rs -> 8689275a, 4c96a829; git log --all -- crates/platform/src/usn.rs crates/platform/src/token.rs -> no commits.
- L1201 [status-stale] The relist with a per-entry identity probe is built, and the Phase F argument has already been restated for it.
  - quote: `Phase F's guarantee (rows read before the listing,   identity reads safe for hard links) must be re-argued for the per-entry probe before it is built.`
  - evidence: crates/scan/src/walk.rs:18-29 ('Why the per-entry probe keeps Phase F's guarantee', with the relist mark read before the listing and ScanLease::probe); Walker::relist at walk.rs:1913.
- L1204 [status-stale] Frames relative to their parent are built (row 3.1.6, Built 2026-12-08). The 'Today' description is the old state.
  - quote: `Today a frame (in RAM and spilled) holds its whole job: the key, the chain and   the full path, so its size grows with depth (28 + 28·d + Σ name bytes; about 290 B at depth 6), and   `pg_spill::codec`'s frame cannot hold it.`
  - evidence: crates/scan/src/frames.rs:105 (struct Child), :137 (Child::job_under), :358 (parent_of); spilled as codec frames.
- L1211 [missing-symbol] No `child_job` function exists. It was removed when frames became relative; the rebuild is `Child::job_under`.
  - quote: `The key, path, chain and device are rebuilt from the     parent, as `child_job` does now.`
  - evidence: git grep child_job -- crates -> no hits; git log -S 'fn child_job' -> last touched in e052e396; crates/scan/src/frames.rs:137 `fn job_under(&self, parent: &Job) -> Job`.
- L1216 [status-stale] Pooled offers only for RAM frames are built (row 3.1.4, Built 2026-12-08). AHEAD has been split, spill_all is gone, and spilled frames are offered again. Also the built refill differs from the text at 1225: a pop at or below the low-water mark loads blocks until it is above the mark, not 'one block'.
  - quote: `Today a frame popped from the spill is never offered to the workers, so a huge folder's spilled   subfolders are listed on the main thread. `spill_all` spills the whole RAM part, including frames already offered.   `AHEAD` (50,000) sits above the RAM limit (16,384), so the pool holds a second copy of every pooled RAM frame.`
  - evidence: crates/scan/src/pool.rs:57 OFFER_WINDOW = 1_024, :66 AHEAD_ENTRIES = 50_000; no `spill_all` or `const AHEAD` in crates/scan/src (only a test-local AHEAD at frames.rs:891); frames.rs:286 `while self.ram.len() <= self.low_water() && self.refill()? {}`; frames.rs:434 spill_older_half.
- L1234 [wrong-value] The line reference is out of date. walk.rs:901-912 is now the batch's ScannedFile/record_file code.
  - quote: `keeps a reparse file's row with no tag check (`walk.rs:901-912`)`
  - evidence: crates/scan/src/walk.rs:1610-1624: `if e.reparse { ... self.batch.reparse.push(FileIdentity::new(volume, e.file_id)) }` (the reparse folder skip and the reparse file kept).
- L1243 [status-stale] Stopping and pausing inside a listing is built. Listing::each returns ControlFlow, and the walk checkpoints every CHECK_EVERY (1,024) entries of a relist; gather breaks its listing on a stop.
  - quote: ``Listing::each` returns ControlFlow, and the pass's checkpoint runs every 1,024   entries. Today the walk checks only at the stack pop.`
  - evidence: crates/scan/src/listing.rs:34 `fn each(...) -> io::Result<ControlFlow<()>>`; walk.rs:127 `const CHECK_EVERY: u64 = 1_024` ('a stop or a pause is seen within this many entries'); walk.rs:236-241 (gather breaks the listing when the walk is stopped).
- L1257 [missing-symbol] order.rs has no `walk_key`. Its keys are `folder_key` and `file_key`, plus `SortedSink`, all unwired. No collation check runs on any listing in the scan or platform crates, so nothing of that kind exists to remove.
  - quote: ``walk_key` (order.rs) and the collation check on every listing go (decided 2026-12-07)`
  - evidence: crates/scan/src/order.rs:38 folder_key, :49 file_key, :115 SortedSink, :17-23 expect(dead_code, 'the walk does not use them yet'); git grep -i collation -- crates/scan/src crates/platform/src/dir* (excluding order.rs) -> no hits.
- L1270 [status-stale] The ambiguous set is no longer a BTreeSet. Ambiguous rows are always noted in the temp table `temp.pair_ambiguous`, inside each batch's transaction (row 3.2.2 Built).
  - quote: `the fresh rows come from `temp.scan_seen` through its unpaired index, in 1,000-id   batches; the tiers run per batch; `ambiguous` is a BTreeSet;`
  - evidence: crates/catalog/src/pair.rs:547-550 note_ambiguous -> `INSERT OR IGNORE INTO temp.pair_ambiguous`; roots.rs:550 CREATE TEMP TABLE pair_ambiguous; the only BTreeSet in pair.rs is a tier's `seen` (pair.rs:325) and seen_volumes.
- L1274 [wrong-behavior] As built (row 3.2.1), in_batches checks a `stop: &dyn Fn() -> bool` closure, not the Control, and the position is a row of `temp.pair_cursor` written in each page's transaction, not pass state.
  - quote: ``in_batches` checks the pass's Control between pages. The position (tier, last id) lives in the     pass's state for as long as the lane's connection (and with it `temp.scan_seen`) lives`
  - evidence: crates/catalog/src/pair.rs:709-724 (in_batches; `if stop() { return Ok(true) }`), :745-750 (INSERT INTO temp.pair_cursor ... in the page's tx); walk.rs:2359 passes `&|| ctl.stop_requested()`.
- L1277 [wrong-behavior] As built, there is no RAM stage and no spill threshold for the ambiguous set: every ambiguous row goes to `temp.pair_ambiguous` directly.
  - quote: `**The ambiguous set** spills to a temp table when it passes one page.`
  - evidence: crates/catalog/src/pair.rs:547-550 (note_ambiguous inserts each row), :244-252 (the table is emptied at a pairing's start).
- L1281 [wrong-value] The line numbers have drifted.
  - quote: `ON files(id)` (`baseline.sql:513`), and `unpaired_with_data` (`pair.rs:521`, `INDEXED BY files_unpaired`)`
  - evidence: crates/catalog/src/baseline.sql:514 `CREATE INDEX files_unpaired ON files(id) WHERE unpaired = 1;`; crates/catalog/src/pair.rs:522 `out.unpaired_with_data = {`, :526 `INDEXED BY files_unpaired`.
- L1289 [status-stale] The paged per-row held step is built in upgrade.rs. mark_unheld_missing is now `#[cfg(test)]`, kept only as the step's whole-table oracle, so no folder-wide production write remains.
  - quote: `One folder-wide write remains: `mark_unheld_missing` (`crates/catalog/src/lifecycle.rs`, `WHERE ext = ?`), which becomes a paged per-row Upgrade step (2.5).`
  - evidence: crates/catalog/src/lifecycle.rs:451-452 `#[cfg(test)] pub(crate) fn mark_unheld_missing`; crates/catalog/src/upgrade.rs:531-537 `fn held(...)` with write_tag 'upgrade.held'; missing_writes.rs ALLOWED lists lifecycle.rs as 'test: mark_unheld_missing, the whole-table oracle of the held step'.
- L1289 [wrong-behavior] No statement writes files.missing. It is derived by the links_file_* triggers, and the authorizer denies any non-trigger write. The sweep only deletes or marks links (DELETE_UNSEEN, MARK_MISSING), and only `links.missing` writes are on the allowlist.
  - quote: `a sweep deletes unseen links per row, then flips `files.missing` per row for the files left with no present link; both kinds of statement are on the allowlist.`
  - evidence: crates/catalog/src/missing_writes.rs:1-4 ('no statement writes `files.missing` at all'), :48-51 FILES_ALLOWED lists test files only; crates/dbfile/src/write_tag.rs:1-5; roots.rs:750-758 DELETE_UNSEEN/MARK_MISSING on `links`.
- L1291 [status-stale] The paged sweep is built (row 3.3 Built). mark_missing now pages folders through FolderPages and SkipMerge, and pages each folder's unseen links by id in short reads.
  - quote: `Today (`crates/catalog/src/roots.rs`): a `Vec` of every folder of the root and a `Vec` of the unseen rows, read in one   snapshot, then per-row writes in batches of 1,000.`
  - evidence: crates/catalog/src/roots.rs:325-327 (mark_missing docs: 'The sweep is paged (D31, 3.3)... Nothing the root holds is read into RAM'), :674-689 (FolderPages, SkipMerge::new(..., SkipSet::All)), :764 write_marks.
- L1296 [wrong-value] The line range has drifted, and the reference is incomplete. A DELETE_UNSEEN fires `links_file_deleted`, not `links_file_updated`.
  - quote: `the file's   `missing` follows from its links (`links_file_updated`, `baseline.sql:784-798`)`
  - evidence: crates/catalog/src/baseline.sql:786-800 links_file_updated; :802-812 links_file_deleted (`UPDATE files SET missing = 1 ... AND NOT EXISTS (... present link)`).
- L1306 [other] The measured query has materially changed. The library-start scan (adopt_hidden_folders) now streams folders in path_key order with an EXISTS over links (`l.missing = 1`, served by links_fm), not a query over the files index. The doc still presents the figure and the files-index remedy as current, and 3.4 also plans to delete the function.
  - quote: `Measured 2026-12-01: the library-start scan for missing files (`crates/catalog/src/removal.rs`, the `missing = 1`   query) took 5.7 s over the files index to find 2,818 rows. A partial index on `missing = 1` makes it proportional to   the missing rows, not to the library.`
  - evidence: crates/catalog/src/removal.rs:304-307 `SELECT fo.id, ... FROM folders fo ... WHERE EXISTS (SELECT 1 FROM links l WHERE l.folder_id = fo.id AND l.missing = 1) ORDER BY fo.path_key`; baseline.sql:490 links_fm ON links(folder_id, mid, missing).
- L1310 [status-stale] Paged hide_pages and drive_one are built (row 3.4.1). Both page folders through FolderPages and links by KeySeek, and drive_one keeps the root_removals.cursor watermark. So the 'Today' text and the first two 'Change' bullets (1315-1317) describe what is already built.
  - quote: ``hide_pages` reads   every present id under the root into a `Vec`, then writes `missing = 1` per row; `drive_one` deletes in `LIMIT 1000`   pages by a folder rarray;`
  - evidence: crates/catalog/src/removal.rs:177-226 (hide_pages: FolderPages + keys.next_page, 'No list of ids is built'), :506-593 (drive_one: FolderPages, KeySeek, `UPDATE root_removals SET cursor`).
- L1334 [status-stale] removal_files_of already reads no Vec of folder ids. It is one count(DISTINCT file_id) statement over the key ranges of all the given removals (D-7).
  - quote: `**`removal_files_of`** becomes one `count(*)` over `under_root!()` per marker, as `drive_one`'s kept query is,     not a Vec of the folder ids under the removals.`
  - evidence: crates/catalog/src/removal.rs:352-377 ('One statement whose folders are the key ranges of the removals' subtrees ... so no list of their folder ids is read into memory (D-7)').
- L1336 [status-stale] adopt_hidden_folders was reworked (D-7). It streams candidate folders in path_key order through an EXISTS on links, with no DISTINCT and no Vec of candidate paths. Each candidate is checked against the existing markers and the last one made, not O(n²). It still makes any number of markers in one durable transaction.
  - quote: `it costs a `DISTINCT … ORDER BY` over every missing file, a Vec of folder     paths, an O(n²) cover check, and any number of markers in one transaction.`
  - evidence: crates/catalog/src/removal.rs:289-292 (doc: 'The candidates are streamed, not collected (D-7)'), :296-326.
- L1339 [wrong-value] All of these line references have drifted.
  - quote: `(`HIDE`,     `removal.rs:43`), and a file goes missing only when no present link is left (`links_file_updated`,     `baseline.sql:784-798`), so a file with a link under another root stays present. The links are deleted in pages in     `drive_one`, not in the hide step (`DELETE_LINKS`, `removal.rs:94`, batches at `removal.rs:459-490`), and the files     left with no link go with them (`DELETE_UNLINKED`, `removal.rs:103`).`
  - evidence: crates/catalog/src/removal.rs:46 HIDE, :123 DELETE_LINKS, :132 DELETE_UNLINKED, drive_one's batches :540-579 (DELETE_LINKS/DELETE_UNLINKED at :573-574); baseline.sql:786-800 links_file_updated.
- L1356 [wrong-behavior] The drain is built (row 3.5.2) with `stop: &AtomicBool`, and the library passes a flag that is never set, so the drain cannot be stopped. It also reads the temp table `temp.pair_outbox` by rowid, so today it is not resumable from any connection (that needs `thumb_forget`, 3.5.4).
  - quote: ``drain_pair_outbox(stop: &dyn Fn() -> bool, forget)` reads a page by id, forgets it through `ForgetMany`   (chunks of 256, `crates/thumbcache/src/writer.rs`), then deletes the page in one transaction. A forget is idempotent,   so this is at-least-once and resumable from any connection. The library passes `&|| ctl.stop_requested()`.`
  - evidence: crates/catalog/src/pair.rs:597 `pub fn drain_pair_outbox(&self, stop: &AtomicBool, forget: impl FnMut(&[FileId]))`, :617 `SELECT rowid, id FROM temp.pair_outbox ORDER BY rowid`; crates/library/src/passes.rs:146 `let never = AtomicBool::new(false);`, :159 `catalog.drain_pair_outbox(&never, &mut forget)`; thumbcache/src/writer.rs:938 FORGET_CHUNK = 256.
- L1365 [renamed-or-moved] `file_by_path` is now `file_by_location`, and there is no `folders.match_key`. The lookup reads the present links of the merged folder (`mfolders.key`, via `links.mid`) through `links_mn`, then keeps the first whose folder `same_location` matches.
  - quote: ``file_by_path` already iterates `folders.match_key` across drives until the rules' `same` check matches (`crates/catalog/src/lookup.rs`).`
  - evidence: crates/catalog/src/lookup.rs:177-200 (file_by_location: `WHERE l.mid = (SELECT id FROM mfolders WHERE key = ?1) ... INDEXED BY links_mn`, `self.rules.same_location(...)`); git grep match_key -- crates/catalog/src -> no hits; git log -S match_key -> d7c09621 (catalog size plan).
- L1373 [wrong-behavior] Under the links model the allowlist governs `UPDATE links ... SET missing`. A separate FILES_ALLOWED list (tests only) covers `files.missing`. The source test is a hand-written SET-clause scanner, not the quoted regex. The pairing's allowed write is the place take (TAKE_PLACE), and ScanWriter's entries are its displace plus its changed and moved link UPDATEs. The list also includes upgrade.rs and several test files.
  - quote: `**Allowlisted statements:** ScanWriter's displace and its changed-file UPDATE (`crates/catalog/src/writers.rs`); pairing's   `take_identity` (`crates/catalog/src/pair.rs`); per-row `mark_missing` (`roots.rs`); the removal's hide (`removal.rs`);   the paged held-extensions step (2.5); fixture-only statements in `fixture/raw.rs` and `fixture/state.rs`. - A source test matches only SET clauses: `UPDATE\s+files\s+SET[^;]*?\bmissing\s*=`.`
  - evidence: crates/catalog/src/missing_writes.rs:17-45 (ALLOWED: writers.rs 'displace ... and its changed and moved link UPDATEs', pair.rs 'the take of a place', upgrade.rs 'the held step', lifecycle.rs test oracle, test files), :48-51 FILES_ALLOWED, :187-260 missing_assignments/clause_end/assigns (no regex); pair.rs:1097-1101 TAKE_PLACE sets `missing = 0`.
- L1378 [wrong-behavior] P is measured on a scratch file fixture of 64 links in one folder, not on the synthetic catalog. It covers two shapes (plain, and each row with a parked write), not the degree toggles 0/1/10/1000. The pin is 2 pages per row (margin 2).
  - quote: `P (pages per row) is pinned by measurement on the synthetic catalog (8.1), not by inference: the worst CACHE_WRITE delta per row over the toggles above, with the margin the test states.`
  - evidence: crates/catalog/src/missing_writes.rs:108-149 (a_driving_row_writes_no_more_pages_than_the_pin: folder_of(&conn, 64), FLIP_FOLDER with 64, plain and parked shapes, P_PIN = 2 at :113).
- L1382 [missing-symbol] No `visit_folder` exists in the walk, and no commit has ever defined one; the name comes from the 2026-11-07 spec. The walk's per-folder work is in `Walker` (consume, relist) and `write_batch` (`ScanWriter::enter` / `record_file`). The same name appears at line 1417 ('inside `visit_folder`').
  - quote: `Listings through the walk's own `visit_folder` are the truth.`
  - evidence: git grep visit_folder -- crates -> no hits; git log -S 'fn visit_folder' -- crates -> none; crates/scan/src/walk.rs:1699 consume, :1913 relist, :838 write_batch.
- L1384 [contradiction] The sentence contradicts itself and the code. Both sets are TEMP tables of the lane's connection, with no scan column, emptied when a walk begins. Regular tables keyed by scan are the 2026-12-07 resume-guard plan, not the current state.
  - quote: `The sets are two: `temp.scan_seen(id, unpaired)` and `temp.scan_seen_links(id)`, made by `ensure_seen` (`crates/catalog/src/roots.rs`) and written through `ScanLease::mark_seen` (`roots.rs`) and the scan writer's `insert_seen` and `insert_seen_link` (`crates/catalog/src/writers.rs`). Both are regular tables keyed by scan, so a resumed scan keeps its claims.`
  - evidence: crates/catalog/src/roots.rs:532-541 (ensure_seen: `CREATE TEMP TABLE IF NOT EXISTS scan_seen(id INTEGER PRIMARY KEY, unpaired ...)`, `scan_seen_links(id INTEGER PRIMARY KEY)`; 'temporary tables of this connection'), :278-286 (begin_scan deletes both).
- L1522 [status-stale] The probes, parking and streamed I/O are built (rows 4.3.1-4.3.3). NEXT_READY survives only as the test oracle NEXT_READY_REFERENCE, the blocked Vec is gone, and copy/hash/verify stream through a 1 MiB buffer.
  - quote: `Today: `NEXT_READY` filters `attempts`, the settle time and `file_id NOT IN rarray(blocked)` and orders by   `temp IS NULL, queued`, which is O(Q) per call; `drain_queue` keeps offline jobs in a `blocked` Vec and counts the queue   per job; the copy, hash and verify read whole files into RAM.`
  - evidence: crates/catalog/src/queue.rs:171-188 next_write (at most 2 x MAX_ATTEMPTS probes of READY_PROBE), :457-461 READY_PROBE, :473-477 `#[cfg(test)] NEXT_READY_REFERENCE`; writeback/src/file.rs:17 STREAM_BUF = 1 << 20, :20 SNIFF_BYTES = 4096; writeback/src/prober.rs:34 PROBE_WAIT 5 s; no `blocked` in writeback/src/lib.rs.
- L1573 [status-stale] The new layout is built (rows 4.4.1-4.4.3): entries_height and entries_height_lru indexes, height_totals and chunk_heights tables, and checkpoints with a walk column. entries_lru is gone.
  - quote: `Today: `entries` (with `UNIQUE(file_id, height)`), `entries_lru`, `data`, `totals`, `limits`, `meta`, `checked` and   `checkpoints`, and three totals triggers.`
  - evidence: crates/thumbcache/src/schema.rs:34 `CREATE INDEX entries_height ON entries(height, file_id)`, :37 `CREATE INDEX entries_height_lru ON entries(height, last_used, bytes)`, :49 height_totals, :56 chunk_heights, :80-85 checkpoints(..., walk BLOB).
- L1615 [status-stale] The paged walk and the spilling merge are built (rows 4.6.1-4.6.3). With no checkpoint, pending::work walks files_present_order per volume in keyset pages. With a checkpoint, it merges in id order and sends the owed items through ExtSort beyond one page.
  - quote: `Today: `pending::work` reads the volumes and the cache's marks, streams the candidates by id (through `files_seq` above   a checkpoint), streams the height's entries by id, collects the owed items into `kept`, and sorts them by (volume,   place).`
  - evidence: crates/thumbs/src/pending.rs:1-17 (module docs: 'A walk ... Catalog::thumb_walk_page ... The changes ... beyond a page they go through an external sort'), :139-158 work(); crates/catalog/src/work.rs:176 thumb_walk_page.
- L1626 [status-stale] `checkpoints.walk` is built, and a stopped walk resumes from it (row 4.6.2). Only the per-batch save (4.7.3) is still open.
  - quote: `Today a stopped first pass starts over; with     paging it resumes from a walk position kept in the cache (`checkpoints` gains a `walk` column for that height and     volume), which the completed round clears.`
  - evidence: crates/thumbcache/src/schema.rs:75-85 (checkpoints.walk: 'a walk of the volume that stopped before it finished'); thumbcache/src/writer.rs:802 WALK upsert; thumbs/src/pending.rs:161-188 (walk resumes from marks.walks).
- L1632 [status-stale] Already done. pending_in, pending_on, pending_for and pending_sql were deleted on 2026-11-28, and the bench uses pg_thumbs::pending_work, which drains pending::work.
  - quote: `**Delete the legacy path:** `pending_in` and `pending_for` (`crates/thumbcache/src/reader.rs`) and     `ThumbCache::pending`, with their 128 MiB cache and in-RAM temp; port their tests and the bench     (`crates/bench/benches/ir/catalog.rs`) to `pending::work`.`
  - evidence: git show 3ee33730 -- crates/thumbcache/src/reader.rs shows '-pub fn pending_in', '-fn pending_for'; git grep 'pending_in\|pending_for' -- crates/thumbcache crates/bench -> none; crates/bench/benches/ir/catalog.rs:174-182 (pending_thumbs via pg_thumbs::pending_work).
- L1734 [status-stale] The hash part is built (rows 6.5.1-6.5.2). The filter reads hash_runs (`present - self >= 1`), and the crossing triggers stamp files.changed. Only the PDQ part is still the pdq_pairs EXISTS.
  - quote: `Today: EXISTS over `analysis_file_hash`, `analysis_pixel_hash` and `pdq_pairs` (`crates/query/src/lib.rs`), and   `NOT_DUPLICATES` adds owed-queue checks.`
  - evidence: crates/query/src/lib.rs:422-431 hash_run! (`EXISTS (SELECT 1 FROM hash_runs hr ... AND hr.present - (f.missing = 0) >= 1)`), :441-443 use it, :83 pdq_pairs EXISTS remains; baseline.sql:1211-1225 hash_runs_status_up/down.
- L1197 [wrong-behavior] Under 3.1.4c (built) there is no separate validate pass over the whole folder. The first listing stops at the first kept entry past the bound, and a folder whose stored rows already pass the bound is streamed with no first listing. The amendment covers only the first point.
  - quote: `**Validate pass,** when a folder overflows: O(1) state (no-id flag, I/O result, count). A failure leaves the folder   unreadable, as today.`
  - evidence: crates/scan/src/walk.rs:11-16 (Streamed: 'A folder with more rows is not listed first... gather... stops at the first kept entry past the bound'), :236-242 gather.

**Owner decisions:**

- {"line":1257,"question":"Should order.rs (folder_key, file_key, SortedSink) be deleted now, as the 2026-12-07 decision says, or kept until 3.9?","context":"The plan says the walk keys and the sorted sink 'go (decided 2026-12-07)'. The code still keeps them, built and unwired under expect(dead_code), and their comments say 'the journal pass uses them' (crates/scan/src/order.rs:1-2, :17-23, :113-114). Status row 3.1.5 also cites SortedSink as built-but-unwired. One of the two has to change."}
- {"line":1356,"question":"Should drain_pair_outbox keep its built `&AtomicBool` stop, or move to the plan's `&dyn Fn() -> bool`? And should the library wire a real stop instead of the never-set flag it passes now?","context":"pair.rs:597 takes `&AtomicBool`. library/src/passes.rs:146-159 passes `AtomicBool::new(false)`, so the drain is never stoppable. Status row 3.5.2 records the signature deviation but not the unwired stop."}
- {"line":1334,"question":"Should removal_files_of stay as built (one statement over all the removals' key ranges), or become the plan's 'one count(*) per marker'?","context":"removal.rs:352-377 counts DISTINCT file_id across all the given removals in a single statement (D-7). The plan text (and status row 3.4.7, which says it 'runs one count(*) per marker') describe a different shape. Either accept the built form and close the item, or rewrite it per marker."}
- {"line":1384,"question":"Where do the durable seen sets for a resumed scan live, and when do the temp tables become regular tables keyed by scan: with 3.9's resume guards or earlier?","context":"D38 and 3.2 assume regular, scan-keyed seen sets and a durable pairing position (decided 2026-12-07). Today the sets, pair_cursor and pair_ambiguous are all TEMP tables of the lane's connection, emptied by begin_scan (roots.rs:278-286, :532-561). 3.2 leaves 'where the position is kept durably' to be specified with 3.9."}

## CLIPPY_LEDGER.md 1-379

agent a2c93a259fb3baa90

**Summary:** The phase tables are still accurate: no Phase 5-14 lint has been enabled, and the decided and not-started statuses match Cargo.toml. The Current configuration and Phase 7 sections are stale. They show the old lint.py steps, the clippy.toml bans without its disallowed-methods list, a vendor/ directory that no longer holds crates, and unsafe-crate counts from before the desktop split and pg-sqlite. Phase 13's model clippy.toml plan now contradicts the tree, and a few internal counts and cross-references are wrong.

- L3 [stale-commit-or-date] The header vouches for content as of 94c4dec0, but the configuration it describes has changed since then: tools/lint.py lost `--timings` (a655a828, 2026-11-28) and gained two clippy steps (601fbbf4 2026-12-01, 863b3550 2026-12-03); the desktop crate was split into area crates with their own unsafe (1aa9ab10, 2026-12-05); pg-sqlite and pg-log's pipeline/mod.rs were added.
  - quote: `> Record: content as of commit `94c4dec0`, 2026-11-26.`
  - evidence: git log 94c4dec0..HEAD -- tools/lint.py shows a655a828, 601fbbf4, 863b3550; git log --diff-filter=D -- crates/desktop/src/gallery.rs -> 1aa9ab10
- L15 [missing-path] There are no vendored crates in vendor/ any more; it holds only README.md. The forks are git dependencies pinned by rev in the root Cargo.toml ([patch.crates-io] and [workspace.dependencies]). This was already true at 94c4dec0.
  - quote: `The vendored crates in `vendor/` are outside the workspace.`
  - evidence: git ls-tree --name-only 94c4dec0 vendor/ -> vendor/README.md only (c988b9c had vendor/dhat, vendor/png, ...); vendor/README.md: "Nothing is copied into this directory any more (it holds only this README)"
- L16 [wrong-behavior] UnsafePolicy checks that crates outside UNSAFE_CRATES forbid unsafe at their root, that the unsafe crates do not forbid it, and that the workspace denies unsafe_code. It does not check that unsafe items carry `#[expect(unsafe_code, reason)]` (the compiler's deny does that).
  - quote: ``UnsafePolicy` in `tools/test_ci_files.py` checks both.`
  - evidence: tools/test_ci_files.py:666-688 (test_every_crate_without_unsafe_forbids_it, test_the_unsafe_crates_do_not_forbid_it, test_the_workspace_denies_unsafe_code)
- L17 [wrong-value] Incomplete: the root clippy.toml also has a disallowed-methods list banning `std::time::SystemTime::now`, `std::env::temp_dir`, `pg_platform::names::rule_path_in` and `pg_platform::names::rule_path_of`, and the test allowances. There is also a crate-level crates/wording/clippy.toml that repeats the root settings and adds clock/thread/file bans.
  - quote: ``clippy.toml` bans `std::collections::HashMap`, `HashSet` and `RandomState`.`
  - evidence: clippy.toml disallowed-methods block; crates/wording/clippy.toml; tools/test_ci_files.py:335-346 ClippyFiles
- L18 [wrong-value] `--timings` was removed from the workspace clippy step.
  - quote: `runs `cargo clippy --workspace --all-targets --locked --timings -- -D warnings``
  - evidence: git show a655a828 -- tools/lint.py: '-... "--locked", "--timings", "--"' -> '+... "--locked", "--"'; tools/lint.py:21
- L19 [wrong-value] The list of per-feature clippy steps is incomplete: lint.py also runs clippy on `pg-dbfile` + `pg-catalog` with `instrumented` and on `pg-desktop` with `qt-thread-test`.
  - quote: `(`pg-gallery` `dhat-heap`,   `pg-model` `specta`, `pg-app` `fault`, `pg-driver` `fault`) and for `fuzz/Cargo.toml``
  - evidence: tools/lint.py:27-42; added in 863b3550 (instrumented) and 601fbbf4 (qt-thread-test)
- L161 [wrong-value] Now 34 crate roots forbid unsafe (bench has no lib/main root), and 12 crates hold unsafe: dbfile, dedup, desktop, desktop-gallery, desktop-library, desktop-media, desktop-search, desktop-shared, platform, sqlite, trace, video.
  - quote: `the 30 crate roots without `unsafe` say `#![forbid(unsafe_code)]`. The five crates with unsafe (`dedup`, `desktop`, `platform`, `trace`, `video`)`
  - evidence: tools/test_ci_files.py:649-662 UNSAFE_CRATES; grep of crates/*/src/{lib,main}.rs for forbid(unsafe_code) -> 34 roots; desktop split 1aa9ab10
- L161 [renamed-or-moved] Since the desktop split, each area crate has its own cxx-qt bridge module with the expect in its own lib.rs, not only desktop/src/lib.rs.
  - quote: `A cxx-qt bridge module carries its expect on its declaration in `desktop/src/lib.rs`.`
  - evidence: crates/desktop/src/lib.rs:9; crates/desktop-gallery/src/lib.rs:7; crates/desktop-{library,media,search,shared}/src/lib.rs:8 all `#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of each bridge")]`
- L161 [contradiction] pg-sqlite has a crate-level inner `#![expect(unsafe_code, ...)]` at the top of its lib.rs (the whole crate is one FFI layer).
  - quote: `No crate-level expect`
  - evidence: crates/sqlite/src/lib.rs:5-8 `#![expect(unsafe_code, reason = "FFI: the SQLite calls the safe rusqlite API lacks ...")]`
- L155 [renamed-or-moved] Stated in the present tense but describes the baseline tree: crates/desktop/src/gallery.rs no longer exists (desktop split into area crates), and the `gallery` crate now forbids unsafe code.
  - quote: `446 hits are in `desktop`, spread over 23 hand-written files (`gallery.rs` and `shell.rs` hold 170 between them), 20 are in `platform`, and the rest are in `gallery`, `trace` and `video`.`
  - evidence: git log --diff-filter=D -- crates/desktop/src/gallery.rs -> 1aa9ab10 (2026-12-05); crates/gallery/src/main.rs:4 `#![forbid(unsafe_code)]`
- L202 [wrong-behavior] The Work is backwards. `self_named_module_files` flags self-named files (`foo.rs` beside `foo/`) and asks for `foo/mod.rs`; renaming `foo/mod.rs` to `foo.rs` is the fix for `mod_module_files`, which is in the Phase 5 list at deny. Enabling both is contradictory.
  - quote: `| `self_named_module_files`              | warn  | 5    | Rename `foo/mod.rs` to `foo.rs`; the module directory stays`
  - evidence: Clippy lint docs (self_named_module_files: 'module layout uses only mod.rs files'; mod_module_files: bans mod.rs). Tree uses self-named files, e.g. crates/desktop/src/bridges.rs + bridges/, crates/bench/benches/ir.rs + ir/
- L111 [status-stale] Listed among the lints with zero hits in the current tree, but crates/log/src/pipeline/mod.rs (a library target, added 2026-11-30) is a mod.rs file that `mod_module_files` flags.
  - quote: `mod_module_files`
  - evidence: git ls-files 'crates/**/mod.rs' -> crates/log/src/pipeline/mod.rs; git log --diff-filter=A -> 094bc085 2026-11-30
- L85 [wrong-value] Some names in the list are in clippy's default-enabled groups: `collapsible_else_if` (style), `nonminimal_bool` and `search_is_some` (complexity), `overly_complex_bool_expr` (correctness). Enabling them adds nothing.
  - quote: `These 171 lints are not in the default set`
  - evidence: Clippy lint group assignments (not re-run here: clippy execution was out of scope)
- L94 [contradiction] The list includes the cargo-group lints `cargo_common_metadata`, `negative_feature_names`, `redundant_feature_names` and `wildcard_dependencies`, which the separate row 'clippy cargo group, except multiple_crate_versions' already covers. That contradicts 'not named elsewhere in this ledger' and counts them twice.
  - quote: `alloc_instead_of_core as_pointer_underscore as_ptr_cast_mut as_underscore branches_sharing_code cargo_common_metadata`
  - evidence: docs/plans/CLIPPY_LEDGER.md:82 (cargo group row) vs lines 94, 112, 116, 126
- L306 [contradiction] The tree contradicts this plan. pg-model is `no_std` (unless its `specta` feature is on), so it has no `std::fs` or `SystemTime`. tools/test_ci_files.py asserts that crates/wording/clippy.toml is the only crate-level clippy.toml, so adding crates/model/clippy.toml would fail that test. The root clippy.toml already bans `SystemTime::now` workspace-wide through disallowed-methods.
  - quote: `Adopt at `deny` in `crates/model/clippy.toml`, banning `SystemTime::now` and `std::fs`, since the library docs describe `model` as pure and WASM-safe. That file replaces the root one, so the root's settings are repeated there`
  - evidence: crates/model/src/lib.rs:22-24 `#![cfg_attr(not(feature = "specta"), no_std)]`; tools/test_ci_files.py:336-341 `self.assertEqual(crate_clippy_names(REPO), ["wording"])` ('The model and the client are `no_std` and need no file'); clippy.toml disallowed-methods
- L307 [wrong-value] The list does not match the tree. No Rust code under tools/ spawns a process (tools/ is Python), and `video` spawns only from its build script. It leaves out pg-testkit's holder (crates/testkit/src/holder.rs) and the platform's drive, sampler, mounts and testing modules. Several test files spawn too.
  - quote: `Each place that spawns a process (`pg-exiftool`, `video`, the platform process code, the tools)`
  - evidence: git grep -l 'Command::new|process::Command' -- 'crates/*.rs': exiftool/src/lib.rs, platform/src/{process,drive,sampler,testing}.rs, platform/src/mounts/source/linux.rs, testkit/src/holder.rs, video/build.rs, plus tests
- L359 [contradiction] The table has 38 rows. The seven baseline counts (use_self 424 through missing_panics_doc 74) are rows 5 to 11, not the last seven. The last seven rows (single_char_lifetime_names through missing_trait_methods) are not in the baseline counts, and the source of rows 12 to 38 is not stated.
  - quote: `The first four hit counts are from the current tree. The last seven are from the baseline counts above.`
  - evidence: docs/plans/CLIPPY_LEDGER.md:321-327 match lines 48-49 (424, 338, 190, 128, 110, 87, 74); lines 349-354 are the last seven rows
- L363 [status-stale] Worded as a to-do, but it is done: the root clippy.toml (and crates/wording/clippy.toml) already set all five allowances.
  - quote: `Test code is excluded from the counts above. Allow the panic-family lints there through `clippy.toml`:`
  - evidence: clippy.toml:2-8 allow-panic-in-tests, allow-print-in-tests, allow-unwrap-in-tests, allow-expect-in-tests, allow-indexing-slicing-in-tests = true

**Owner decisions:**

- {"line":306,"question":"Should the Phase 13 `disallowed_methods` row be marked superseded or done, now that the root clippy.toml bans `SystemTime::now` (and more) workspace-wide and pg-model is `no_std`? Or do you still want a `std::fs` ban for pg-model's `specta` build, which is std and would need the crate-level file the ClippyFiles test now forbids?","context":"The row is 'decided: adopt' in crates/model/clippy.toml. The code went another way: the bans are at the root, wording has the one crate file, and test_ci_files.py asserts no other crate-level clippy.toml exists."}
- {"line":202,"quote":"","question":"Module-file layout: `self_named_module_files` (Phase 8, warn) and `mod_module_files` (Phase 5, deny) enforce opposite layouts. Which layout is the policy? The tree is mostly self-named files plus a few mod.rs files, e.g. crates/log/src/pipeline/mod.rs and test common/mod.rs.","context":"Whichever is chosen, the other lint moves to Phase 14 (not recommended)."}

## CATALOG_SIZE_PLAN.md 1-524

agent af2987449671470d4

**Summary:** The doc is heavily stale. Its Status (2026-11-26) and the 2026-11-25 re-base predate the links split (ae11be8c), the frozen baseline with migrations (schema v4), the phased rebuild, the paged Upgrade Keys step, content_gen, and the deletion of `pending_for`. Many names it gives as current (`files_mn`, `files_fm`, `file_by_path`, `core::register`, `copy_tables`, `folders.match_key`, `analysis_borders_due`) have moved or are gone, and the Record header predates the doc's own 2026-12-07 edit.

- L3 [stale-commit-or-date] The header vouches for content as of 3ee33730, but the doc was edited after it (ae81cd80, 2026-12-07: the identity order, the collision rule and the collation wording). Also, 3ee33730 itself removed `pending_for`, which the doc still describes as existing (line 76), so the content was not accurate at that commit either.
  - quote: `> Record: content as of commit `3ee33730`, 2026-11-28.`
  - evidence: git log -- docs/plans/CATALOG_SIZE_PLAN.md shows ae81cd80 2026-12-07 after 3ee33730; git show 3ee33730 -- crates/thumbcache/src/reader.rs removes `fn pending_for`.
- L7 [status-stale] Phases 1 and 2 were committed the same day. Since then the MFT plan's step 1 (the files/links split), the content generation, the paged Upgrade and the phased rebuild have also landed on top of them. The Status says none of this.
  - quote: `**Phases 1 and 2 are built** (uncommitted when this was written)`
  - evidence: d7c09621 2026-11-26 'Catalog: the size plan — interned folders and volumes, coded columns, the NTFS name key'; ae11be8c 2026-12-03 'files and links split'; 7a607430 2026-12-03 content_gen; 8689275a 2026-12-01 bounded-memory rounds.
- L14 [status-stale] The figure is still given as the plan's result, but the layout it measured is gone. The links split moved name/mid/ext/size/mtime into `links` and added indexes this plan had removed or never had: `links_name(folder_id, name)` (the old `files_folder` duplicate of the name), `links_file`, `files_present_order`, `files_borders_due`, `files_unpaired`. The 192.7 MiB (and the ~200 MiB in the title) no longer describes today's layout.
  - quote: `**G3:** the carried file is 192.7 MiB after its owed `VACUUM` (D6), from 426.3 MiB: `files` 72.7, `files_mn` 39.3,`
  - evidence: crates/catalog/src/baseline.sql:487-513 (links_mn, links_fm, links_name, links_file, files_present_order, files_borders_due, files_unpaired); links_name and links_file added in ae11be8c, files_present_order in 8689275a.
- L39 [renamed-or-moved] The index is now `links_fm ON links(folder_id, mid, missing)`. The composite foreign key (and its ON UPDATE CASCADE, line 41) is on `links`, so a folder's re-key carries its links' `mid`, not its files'.
  - quote: `- **`files_fm` is `(folder_id, mid, missing)`**, not `(folder_id, missing)`: its leading pair is the composite foreign`
  - evidence: crates/catalog/src/baseline.sql:490 `CREATE INDEX links_fm ON links(folder_id, mid, missing);` and :403 `FOREIGN KEY(folder_id, mid) REFERENCES folders(id, mid) ON UPDATE CASCADE` on `links`.
- L43 [renamed-or-moved] `register` is not in core.rs. It is `schema::register` (crates/catalog/src/schema.rs:396), which core.rs imports. `bring_to` calls it at schema.rs:198, and `core::read_only` calls it at core.rs:244.
  - quote: ``core::register` takes the rules, and `core::read_only` registers it on the readers.`
  - evidence: crates/catalog/src/schema.rs:396 `pub(crate) fn register(conn: &Connection, rules: PathRules)`; crates/catalog/src/core.rs:21 `use crate::schema::register;`
- L49 [wrong-behavior] The phased rebuild now makes the folders' keys, merges and tree in its own steps (`copy:keys`, `copy:merge`, `copy:tree`, rebuild/folders.rs), before any link is copied. `recompute_keys` is test-only (#[cfg(test)]) and does not move them. Also, `copy_tables`, which line 395 names, was removed in 8689275a.
  - quote: ``mfolders` is one placeholder row the copied folders hold until   `recompute_keys` moves each to its key's row.`
  - evidence: crates/catalog/src/rebuild/folders.rs:1-16; crates/catalog/src/rebuild.rs:947 (placeholder) and :2076-2077 ('as the folders' copy made it ([`folders`])'); crates/catalog/src/lifecycle.rs:234 `#[cfg(test)] pub(crate) fn recompute_keys`; git log -S'fn copy_tables(' -> 8689275a.
- L62 [contradiction] The baseline is now frozen at version 1, and every layout change is a migration. `MIGRATIONS` holds three migrations (v2 to v4) and `CATALOG_SCHEMA_VERSION` is 4. A catalog of an earlier version is migrated in place, and the rebuild is only for a layout that no version describes. D5's 'Both phases are edits to baseline.sql' was right at the time, but any further change from this plan is now a migration.
  - quote: `- **No migrations.** The chain was baked into one baseline (`crates/catalog/src/baseline.sql`, `BASELINE_SCHEMA = 1`,   `MIGRATIONS` empty), and the baseline is edited in place until the first release`
  - evidence: crates/catalog/src/baseline.sql:3-4 'Frozen at version 1: each change after it is a migration'; crates/catalog/src/schema.rs:94-101 (three migrations); crates/model/src/versions.rs:62 `CATALOG_SCHEMA_VERSION: i64 = 4`; commit 2d4cdcc0 2026-12-08 'a new table is a migration'.
- L28 [wrong-value] The rule now makes an exception for the catalog's schema, which is raised by one with each migration before the first release too.
  - quote: `(the rule, which covers every versioned thing before the first release, is in   `crates/model/src/versions.rs`)`
  - evidence: crates/model/src/versions.rs:5 '**Before the first release nothing versioned is bumped, but the catalog's schema.**' and :12-14.
- L68 [status-stale] This 'now' describes 2026-11-25. Today `folders` has no `match_key` (it is `mfolders.key`). It has `parent_id`, `name`, `name_key`, `volume`, `path`, `path_key` (the location key, led by the volume serial), `mid`, `directory_id` and `present`. `KEY_ALGO_VERSION` is 1, which line 29 of this same doc also says. The mark is the table hash, not the toolchain's Unicode version.
  - quote: `- **The folder keys moved since.** `folders` is now `(path, path_key UNIQUE, match_key)` (`KEY_ALGO_VERSION = 2`,`
  - evidence: crates/catalog/src/baseline.sql:314-329; crates/model/src/versions.rs:76 `KEY_ALGO_VERSION: i64 = 1`; crates/catalog/src/types.rs:306-312 key_version_text uses upcase::TABLE_HASH.
- L75 [missing-symbol] `pending_for` was deleted in 3ee33730, and no thumbnail-cache connection attaches the catalog any more. The same stale claim is repeated at lines 168-169.
  - quote: `Only the legacy `pending_for` (`crates/thumbcache/src/reader.rs`) still does, and   `docs/plans/BOUNDED_MEMORY_PLAN.md` step 4.6 deletes it.`
  - evidence: git log -S'fn pending_for' -- crates/thumbcache -> 3ee33730 removes it; no ATTACH in crates/thumbcache/src or crates/thumbs/src; crates/thumbcache/Cargo.toml header: 'It reads no catalog table or view'.
- L78 [status-stale] This order has run. The MFT plan's step 1 moved `mid`, `name`, `ext` and the name index to `links` (`links_mn`). The bounded-memory plan's Phase 2 pieces (2.2 rebuild, 2.5 Upgrade, 2.6 counters) are built.
  - quote: `The order is fixed: this plan's Phase 2 lands first, then   the MFT plan's step 1, then the bounded-memory plan's Phase 2 (its Q-N3). So Phase 2 below targets today's `files`, and   the MFT plan's step 1 then moves `mid`, `name`, `ext` and `files_mn` to `links` (D7).`
  - evidence: ae11be8c 2026-12-03 'Catalog: files and links split, every reader on links'; crates/catalog/src/baseline.sql:391-404, 487; BOUNDED_MEMORY_PLAN.md:16 'Built: ... the rebuild state machine (2.2) and the Upgrade's batches (2.5)'.
- L128 [renamed-or-moved] `file_by_path` is now `Catalog::file_by_location` (crates/catalog/src/lookup.rs:179). The same rename applies at lines 175-176 and 406.
  - quote: `- **Identity** is exact bytes, always (pairing, `replaced_by`, `unchanged`, `file_by_path`'s final check).`
  - evidence: git log -S'fn file_by_path' -> 85ae532f 2026-12-03 'Locations everywhere above the system calls'; crates/catalog/src/lookup.rs:179 `pub fn file_by_location`.
- L131 [contradiction] The decided tie-break is not built. The grid still orders by (merged key, name key, link id). Phase 2 in this same doc (line 365) still says the grid orders by `(mfolders.key, path_name_key(name), id)`. Nothing in the doc says the 2026-12-07 order is unbuilt.
  - quote: `- **Order** is the catalog's canonical name order: the byte order of the equivalence key, then the exact name bytes, the volume and the file reference, not the row id (decided 2026-12-07).`
  - evidence: crates/catalog/src/browse/read/grid.rs:278 `ORDER BY mf.key {dir}, path_name_key(l.name) {dir}, l.id {dir}`.
- L134 [renamed-or-moved] The name is `links.name` and the index is `links_mn ON links(mid, missing, path_name_key(name))`. `path_name_key` is registered inside `pg_query::register_functions` itself, not beside it. `register` lives in crates/catalog/src/schema.rs, not core.rs.
  - quote: ``files.name` stays `BLOB` (exact bytes). A function `path_name_key(name BLOB) -> BLOB`, built per `PathRules`, is registered on every catalog connection beside `pg_query::register_functions` and the `rarray` module (`register`, `crates/catalog/src/core.rs`, with the connection's rules passed in), with the deterministic flag. The index is `files_mn(mid, missing, path_name_key(name))`.`
  - evidence: crates/catalog/src/baseline.sql:395, 487; crates/query/src/lib.rs:526-528 (register_functions creates path_name_key); crates/catalog/src/schema.rs:396-398.
- L153 [missing-symbol] `folders.match_key` no longer exists: `mfolders.key` replaced it. `folders.path_key` is now the location key (the volume serial, then the place's key, `PathRules::location_key`). The folders also store a per-part `name_key`.
  - quote: `- **Folder keys use the same mapping.** `folders.path_key` and `folders.match_key` (and so `mfolders.key`, which is the   `match_key`)`
  - evidence: crates/catalog/src/baseline.sql:298-329 (no match_key column; path_key 'the location's key: the volume's serial, then the place's key').
- L159 [wrong-behavior] `set_key_version` and `recompute_keys` are now `#[cfg(test)]` oracles (`set_key_version` is marked dead code). In production, a changed mark is the Upgrade's Keys step: `begin_marks` raises it, then batched, paged pages run, and then `REINDEX links_mn` (upgrade.rs). It runs before any scan, not in the open's transaction. The bounded-memory plan's step 2.5, which line 164 says 'pages it', is built. `REINDEX files_mn` is now `REINDEX links_mn`.
  - quote: `- **Version stamp:** the `key_version` mark exists (`KEY_ALGO_VERSION`, with `set_key_version` and `recompute_keys` in   `crates/catalog/src/lifecycle.rs`).`
  - evidence: crates/catalog/src/lifecycle.rs:234-237, 324-331 (#[cfg(test)], #[expect(dead_code)]); crates/catalog/src/upgrade.rs:27-33, 244, 571 `REINDEX links_mn`, 705-709 recompute_keys_all 'paged'; BOUNDED_MEMORY_PLAN.md:16 '(2.5)' built.
- L172 [status-stale] This was built, on links. `SAME_NAME` and `REPLACED_BY` read `links l INDEXED BY links_mn ... WHERE l.mid = ? AND l.missing IN (0, 1) AND path_name_key(l.name) = path_name_key(?) AND l.folder_id = ? AND l.name = ?`. The 'today' form no longer exists.
  - quote: `The pairing name lookup (today   `folder_id = ? AND name = ? AND id <> ?`, `crates/catalog/src/pair.rs`) becomes   `INDEXED BY files_mn ... WHERE mid = ? AND missing = ? AND path_name_key(name) = ? AND name = ? AND id <> ?``
  - evidence: crates/catalog/src/pair.rs:868-892.
- L194 [wrong-value] The helper `changed_since` now reads links joined to files: `WHERE max(l.changed, f.changed) > ?1 ORDER BY l.id`.
  - quote: `the one range read is a test helper (`test_support.rs`, `WHERE changed > ?1 ORDER BY id`), which becomes a scan.`
  - evidence: crates/catalog/src/test_support.rs:234-238.
- L225 [wrong-behavior] `files.content_gen` is built (7a607430, 2026-12-03), but it is bumped differently from what this says. It goes up on each change of size or mtime (the `links_file_*` triggers) and on each write the app makes into the file; there is no journal reason. Also, not every store compares it: `analysis` does (and `stale!()`), and so does the thumbnail cache's `Source` (mtime, rotation, content_gen; no size or kind). `placeholders` and `file_failures` have no `content_gen` column.
  - quote: `**`content_gen` (2026-11-25).** The MFT plan adds `files.content_gen`, bumped by an external data-change reason from the journal, so a rewrite that restores size and mtime is caught. It is added to the triple, not put in its place: the stores compare (size, mtime, rotation or turns, kind, content_gen).`
  - evidence: crates/catalog/src/baseline.sql:370-375 (content_gen comment), :27 analysis.content_gen, :143-156 file_failures and :229-236 placeholders (no content_gen); crates/catalog/src/sql.rs:8-15; crates/thumbcache/src/lib.rs:101; commit 7a607430.
- L240 [broken-link] The MFT plan was rewritten (ae81cd80). Its Catalog section is §5, numbered 5.1 to 5.7, with no item 8. The carry is §5.7 'The carry'.
  - quote: `the same "converted tables" notion the MFT plan's step 1 needs for its split (its   Catalog, item 8).`
  - evidence: docs/plans/NTFS_MFT_SCAN_PLAN.md:607 '### 5. Catalog', :988 '**5.7 The carry.**'.
- L241 [status-stale] Step 3.6 of the bounded-memory plan now says 'The command line is gone, so the step does not apply.'
  - quote: `the bounded-memory plan ranges over the folder key in steps 3.6, 4.1 and 7.4`
  - evidence: docs/plans/BOUNDED_MEMORY_PLAN.md:1365.
- L247 [wrong-behavior] The phased rebuild (8689275a) sets the indexes aside during the copy and makes each from its saved text afterwards (the Index phase). Folder keys are made before any link is copied, so no index entries move. The rebuild no longer sets `meta.vacuum_owed`: the copy keeps the new file's own mark (0 with incremental auto-vacuum). `vacuum_owed` is now set only by `bring_to` for a file made without incremental auto-vacuum.
  - quote: `A rebuild writes a fresh file, but not a compact one: the carry fills the indexes row by row (in id order, not key order), and the key recompute moves every file's index entries.`
  - evidence: crates/catalog/src/rebuild.rs:9-15 (copy with triggers and indexes set aside; 'Index. Each index is made from its saved text'); :1606-1618 and test :2479-2487 'the_copy_keeps_the_new_files_vacuum_mark' (0 after rebuild); git show 8689275a removes `UPDATE meta SET value = 1 WHERE key = 'vacuum_owed'` from rebuild.rs; crates/catalog/src/schema.rs:224-229.
- L257 [status-stale] D7 is built (ae11be8c), and differently from what it says. `links_mn` keeps the `missing` term: `links_mn(mid, missing, path_name_key(name))`. A link not seen is deleted only when its file has another present link, and the file's last link is kept as missing. Extra link indexes were added: `links_name(folder_id, name)` and `links_file(file_id, missing)`.
  - quote: `### D7. With links, the name index moves (the MFT plan's step 1)  After this plan, the MFT plan's step 1 splits `files` into `files` (identity and per-file data) and `links` (folder, name, ext, order).`
  - evidence: crates/catalog/src/baseline.sql:383-404 (links comment: 'kept as missing when it was the file's last'; `missing` column), :487 links_mn, :490 links_fm, :495 links_name, :498 links_file.
- L273 [status-stale] The extension has landed: `volumes` now has `label` and `guid_path`, and `folders.volume` and `directories.volume` reference it too.
  - quote: `Phase 2 interns the volume: `volumes(id INTEGER PRIMARY KEY, serial INTEGER NOT NULL UNIQUE)`, and `files.volume` becomes its id. The MFT plan's step 1 extends this same table (`guid_path`, `label`,`
  - evidence: crates/catalog/src/baseline.sql:291-296, 318, 338.
- L356 [status-stale] Neither 'replaces' still holds as a statement of today's layout. A `(folder_id, name)` index is back as `links_name`. `files_present_order ON files(volume, file_ref & ...) WHERE missing = 0` is an index for present files, and work.rs pins it (`INDEXED BY files_present_order`), not `files_fm` as line 393 says. `files_to_import` changed its columns too.
  - quote: `CREATE INDEX files_fm ON files(folder_id, missing);                 -- replaces files_folder AND files_present`
  - evidence: crates/catalog/src/baseline.sql:495, 505; crates/catalog/src/work.rs:455 `INDEXED BY files_present_order`; :503 files_to_import ON files(volume, file_ref & 0xFFFFFFFFFFFF).
- L395 [missing-symbol] `copy_tables` no longer exists (only the test oracle `copy_tables_oracle`). The rebuild is now a phased state machine: the copy runs in batches, the folders first, then the deferred tables, and the conversions are `rebuild::converted` plus the migrations' Rust steps.
  - quote: `- **Rebuild path (the carry, D5):** `copy_tables` (`crates/catalog/src/rebuild.rs`) copies shared columns by name, then   runs the conversions.`
  - evidence: git log -S'fn copy_tables(' -> 8689275a; crates/catalog/src/rebuild.rs:1-20, 2084, 2200.
- L427 [status-stale] Done: the `analysis_borders_due` table is gone, and the flag is `files.borders_due` with the partial index `files_borders_due`.
  - quote: `**`analysis_borders_due`** empties as the borders pass runs (the bounded-memory plan's   step 2.1 moves the flag to `files`).`
  - evidence: crates/catalog/src/baseline.sql:378 `borders_due`, :508-509 `files_borders_due`; no `analysis_borders_due` in crates/.
- L477 [status-stale] The Cargo.toml header no longer mentions `thumb_folders` (it now says the cache reads no catalog table or view), so this docs item is already done or moot.
  - quote: `the header comment of `crates/thumbcache/Cargo.toml` (stale `thumb_folders`)`
  - evidence: crates/thumbcache/Cargo.toml:11-14; grep 'thumb_folders' crates/thumbcache/Cargo.toml -> no match.
- L503 [wrong-value] The workspace's rusqlite is now the fork at 0.43.0 (rev 6f5c6da), so the cited path's version is out of date.
  - quote: ``rarray` (`rusqlite-0.41.1/src/vtab/array.rs`)`
  - evidence: Cargo.lock:2560-2562 rusqlite 0.43.0 git rev 6f5c6dab.
- L168 [missing-symbol] `pending_for` is gone (3ee33730), and no thumbnail-cache connection attaches the catalog, so this registration target no longer exists.
  - quote: `on any thumbnail-cache connection that still attaches the catalog (only   the legacy `pending_for`, until the bounded-memory plan deletes it)`
  - evidence: git show 3ee33730 -- crates/thumbcache/src/reader.rs (removes pending_for); crates/thumbcache/Cargo.toml:11-14.

**Owner decisions:**

- {"line":131,"question":"Is the 2026-12-07 name order (equivalence key, then exact bytes, volume, file reference; not the row id) still to be built, and in which plan's Status is it tracked? Or should the doc return to today's (key, name key, link id) order?","context":"grid.rs:278 orders by `mf.key, path_name_key(l.name), l.id`, and Phase 2 (line 365) states the id tie-break. This plan has no Status table row for the change, so it is unclear whether it is owed or was dropped."}
- {"line":158,"question":"Where is the 2026-12-07 collision rule (a same-parent, same-name-key folder with a different directory identity is recorded, not merged) to be built and tracked?","context":"Today folders are UNIQUE(parent_id, name_key). The key recompute and the rebuild's copy:merge step merge folders that share a key (lifecycle.rs recompute oracle, rebuild/folders.rs merge_same_keys), and tree.rs:159-160 re-points a row to another directory's identity. No collision record exists in crates/catalog or crates/scan, and neither the MFT nor the bounded-memory plan lists it."}
- {"line":24,"question":"Should this plan get its own Status table (built, open, superseded), now that Phases 1 and 2 are committed and D7, D8's extension, content_gen and the step 2.5 paging have landed? The prose Status of 2026-11-26 is now mostly history.","context":"Still open per the doc: the Linux pass (step 7), the benchmarks (step 6) and the step 8 docs. The step 8 docs are confirmed still undone: SCAN_OPTIMIZATION_PLAN.md D1 still says 'keep it', WEB_CLIENT_DESIGN.md and DECODE_ONCE_PLAN.md still cite `files_changed`/`order_key`, and UROCISSA_COMPARISON.md still pages on `order_key`. The repo's convention is a Status table inside the plan."}
- {"line":1,"question":"Is the ~200 MiB target (title, G3's 192.7 MiB) still the goal after the links split added `links_name(folder_id, name)`, `links_file`, per-link size/mtime/created and `files_present_order`? Should G3 be re-measured on today's layout?","context":"Phase 2 removed `files_folder (folder_id, name)` to save 30 MiB, and `links_name` brings that shape back on `links`. Measurements cannot be redone in this review."}

## BOUNDED_MEMORY_PLAN.md 1-612

agent ae845959beff87827

**Summary:** Lines 1–612 are substantially stale. The record header predates three later edits of the doc, and 42 commits since 4f6db808 moved almost every line citation in the Status table. Several claims are now wrong: the §1.2 schema rule (the baseline is frozen and migrations exist), recompute_keys_all as production code (now test-only), seven write tags (now eight), removal_files_of as unbuilt, 'not run since fe136ad9' for lint, the deleted ADAPTIVE_READERS_PLAN link, recent_errors (the function is recent_write_errors), and the identity set in the §2 scan bounds (removed 2026-12-08).

- L3 [stale-commit-or-date] The header says the content dates from 4f6db808, and line 12 says every state was checked against the code at that commit. Three later commits edited the doc to describe code that landed after it: 2d4cdcc0 (rows 2.2.11 and 2.2.12), e052e396 (1.6.11, 3.1.2, 3.1.4, 3.1.4a, 3.1.6) and 856bea70 (1.4.6, 3.1.4b, 3.1.4c). Separately, 42 commits since 4f6db808 have moved most of the line citations in Evidence (see the findings below).
  - quote: `> Record: content as of commit `4f6db808`, 2026-12-07.`
  - evidence: git log 4f6db808..HEAD -- docs/plans/BOUNDED_MEMORY_PLAN.md lists 856bea70 (2026-12-10), e052e396 (2026-12-08) and 2d4cdcc0 (2026-12-08); git log --oneline 4f6db808..HEAD | wc -l = 42
- L16 [wrong-value] 2d4cdcc0 put a two-line header comment at the top of baseline.sql, which moved every later line down by one. `CREATE TABLE links(` is now at line 391.
  - quote: `the `links` table and its writers (`baseline.sql:390`)`
  - evidence: crates/catalog/src/baseline.sql:391 `CREATE TABLE links(`; git diff 4f6db808 HEAD -- crates/catalog/src/baseline.sql shows the header growing from 1 line to 2
- L27 [wrong-value] The baseline.sql citations in rows Pre-2.1 to Pre-2.6 are one line low, because of the header line added in 2d4cdcc0. Also, the link triggers (`links_file_inserted`, `links_file_updated`, `links_file_deleted`, `links_unpark_writes*`) are now redefined by migration v4, so baseline.sql no longer shows their current form.
  - quote: ``baseline.sql:390`; `links_mn`, `links_fm`, `links_name`, `links_file` (:486–497)`
  - evidence: baseline.sql:391 links; :487 links_mn; :490 links_fm; :495 links_name; :498 links_file; folders :314–329; folders_present_* triggers :858–870; directories :336–341 with file_ref at :339; crates/catalog/src/migrations/v4_link_triggers_unsorted.sql drops and recreates the link triggers
- L36 [status-stale] The VOLUME_OFFLINE plan's own step-11 row says the windowed run was approved on 2026-12-07 and has not been run yet. 'Needs your OK' is therefore out of date, although MFT row 1.13 still says the same thing.
  - quote: `| Pre-2.8 | Screenshot check (MFT 1.13) | Not built | `VOLUME_OFFLINE_PLAN.md` step 11 | Needs your OK (a windowed run) |`
  - evidence: docs/plans/VOLUME_OFFLINE_PLAN.md:110 row 11.11: "Approved on 2026-12-07 (\"you can run windowed\"); not yet run" (added in 53cda86d, after 4f6db808)
- L38 [wrong-value] The rusqlite pin at rev 6f5c6dab… is on line 175 of Cargo.toml, not 173.
  - quote: ``Cargo.toml:173``
  - evidence: Cargo.toml:175 `rusqlite = { git = "https://github.com/darktorres/rusqlite", rev = "6f5c6dabe091ff96a521670f0f831ee8689743ba" }`
- L40 [status-stale] The pin moved to 6f5c6da in 5b97f85e (2026-12-02) and has not changed since. Later commit messages record `just lint` passing on that pin: 863b3550 (2026-12-03) and 7b9b2a3d (2026-12-09). 07cdf443 records that on Linux the lint, cargo-deny and both module scans passed, and says the workspace tests have not run there since.
  - quote: `| Pre-3.3 | `just lint` and `check-linux` pass with this pin | Not built | not run with this pin | Run them when asked |`
  - evidence: git log -S6f5c6dabe… -- Cargo.toml → 5b97f85e 2026-12-02; 863b3550 'Lint: clippy, rustdoc, boundaries, Markdown and feature coverage pass'; 7b9b2a3d 'Lint: the first-import work passes just lint'; 07cdf443 message: 'On Linux, lint, cargo-deny and both module scans pass; the workspace tests have not run there since'
- L46 [wrong-value] The `temp_store = FILE` and `journal_size_limit` setting and its doc lines have moved. Lines 133–135 are now the busy-timeout doc comment.
  - quote: ``schema.rs:133–135``
  - evidence: crates/catalog/src/schema.rs:146 and :149 (doc), :152 `PRAGMA cache_size = -8192; PRAGMA temp_store = FILE; PRAGMA journal_size_limit = 67108864;`
- L51 [wrong-value] `writes()` is defined at role.rs:88. Line 79 is a match arm.
  - quote: ``role.rs` (roles; `writes()` at :79)`
  - evidence: crates/catalog/src/role.rs:88 `pub const fn writes(self) -> bool {`
- L52 [wrong-value] `attach_uri` is now used at rebuild.rs:1423, not 1282. Row 2.2.4 (line 144) has the same stale citation.
  - quote: ``platform/src/sqlite.rs:97`, used at `rebuild.rs:1282``
  - evidence: crates/catalog/src/rebuild.rs:1423 `let uri = attach_uri(&kept, AttachMode::Ro)`; sqlite.rs:97 is still correct
- L53 [wrong-value] progress.rs has been rewritten (2825e288, 00e13c0d). `install_progress` is now at :42 and `progress_calls` at :183.
  - quote: ``dbfile/src/progress.rs:23`; `progress_calls` (:75)`
  - evidence: crates/dbfile/src/progress.rs:42 `pub fn install_progress`; :183 `pub fn progress_calls() -> u64`
- L54 [wrong-value] `wal_high_water` is now defined at progress.rs:121.
  - quote: ``dbfile/src/progress.rs:52``
  - evidence: crates/dbfile/src/progress.rs:121 `pub fn wal_high_water(path: &str) -> u32`
- L55 [wrong-value] The three `guard_writes` calls have moved within open.rs.
  - quote: ``open.rs:93, 204, 289``
  - evidence: crates/catalog/src/open.rs:114, :254, :322 `pg_dbfile::guard_writes(&mut conn)?;`
- L56 [wrong-value] There are now eight production write tags: 77b557b0 added `scan.unsettle`. All the line citations except upgrade.rs:537 have also moved.
  - quote: `| 1.2.6 | Seven production write tags | Built | `scan.displace`, `scan.changed`, `scan.moved` (`writers.rs:535, 162, 182`), `roots.mark_missing` (`roots.rs:634`), `removal.hide` (`removal.rs:177`), `upgrade.held` (`upgrade.rs:537`), `pair.identity` (`pair.rs:1008`)`
  - evidence: git grep 'write_tag("': writers.rs:299 scan.unsettle, :440 scan.changed, :460 scan.moved, :873 scan.displace; roots.rs:777; removal.rs:216; upgrade.rs:537; pair.rs:1106. git log -S'scan.unsettle' → 77b557b0
- L59 [status-stale] Re-checked at HEAD and confirmed: the WAL hook and the WalMarks map are keyed by `conn.path()`, the main file's open path, not by the database the hook names. The 'not re-checked' caveat and the 'Re-check at HEAD first' next step can go.
  - quote: `the hook keys by the main file's open path (not re-checked) | Re-check at HEAD first`
  - evidence: crates/dbfile/src/progress.rs:155 `let Some(path) = conn.path()...`; :156 `let marks = marks_of(&path);`; :106 `WAL_MARKS: Mutex<BTreeMap<String, Arc<WalMarks>>>` keyed by path
- L67 [wrong-value] `Patience` is declared at transaction.rs:47. Line 58 is the doc comment of `wait_for_writers`.
  - quote: ``transaction.rs:58` (`Patience`)`
  - evidence: crates/catalog/src/transaction.rs:47 `pub struct Patience {`; :59 `pub fn wait_for_writers`
- L68 [wrong-value] `WriteBatch` is declared at batch.rs:53.
  - quote: ``batch.rs:52``
  - evidence: crates/catalog/src/batch.rs:53 `pub struct WriteBatch<'c> {`
- L71 [wrong-value] `hold_wal_under_ceiling` is defined at batch.rs:208. Line 155 is inside `background_transaction`. The described behaviour still matches the code.
  - quote: ``hold_wal_under_ceiling` (`batch.rs:155`)`
  - evidence: crates/catalog/src/batch.rs:208 `pub(crate) fn hold_wal_under_ceiling(conn: &Connection, ceiling: u64, stop: &AtomicBool)`
- L72 [wrong-value] `wal_frames` is defined in pg-sqlite, not in batch.rs. batch.rs calls it at :214. The claim that it drops pnCkpt still holds: it returns only `u32` log frames.
  - quote: ``wal_frames` drops `pnCkpt` (`batch.rs:161`)`
  - evidence: crates/sqlite/src/lib.rs:41 `pub fn wal_frames(conn: &Connection) -> rusqlite::Result<u32>`; crates/catalog/src/batch.rs:214 `let frames = u64::from(wal_frames(conn)?);`
- L73 [wrong-value] `PAGES_PER_ROW` is at batch.rs:33.
  - quote: ``PAGES_PER_ROW = 40` (`batch.rs:32`)`
  - evidence: crates/catalog/src/batch.rs:33 `pub(crate) const PAGES_PER_ROW: u64 = 40;`
- L74 [wrong-value] `WriteBatch::new` is at batch.rs:78. Its signature is now `(conn, row_limit, foreground)`.
  - quote: ``WriteBatch::new` (`batch.rs:77`)`
  - evidence: crates/catalog/src/batch.rs:78 `pub fn new(conn: &'c Connection, row_limit: usize, foreground: bool)`
- L78 [wrong-value] `SkipMerge`, `paged` and the mark-missing sweep's use of `SkipMerge` have moved. The KeySeek, next_page, FolderPages and under_range! citations are still correct.
  - quote: ``SkipMerge` :196, `paged` :356); `under_range!` (`sql.rs:61`); `SkipMerge` is read by the mark-missing sweep (`roots.rs:656`)`
  - evidence: crates/catalog/src/subtree.rs:199 `pub(crate) struct SkipMerge`, :359 `pub(crate) fn paged`; crates/catalog/src/roots.rs:689 `SkipMerge::new(conn, rules, SkipSet::All)`
- L83 [wrong-value] `sweep_staged` is now called from open.rs:222.
  - quote: `run on open (`open.rs:185`)`
  - evidence: crates/catalog/src/open.rs:222 `pg_platform::file::sweep_staged(folder)`
- L98 [wrong-value] `lower_total` and `raise_total` are now at control.rs:672 and :678.
  - quote: ``jobs/src/control.rs:650, 656``
  - evidence: crates/jobs/src/control.rs:672 `pub fn lower_total`, :678 `pub fn raise_total`
- L107 [wrong-value] After the shift in baseline.sql, the `kind` column is at line 218.
  - quote: `the lease is a `kind` column on `scan_leases` (`baseline.sql:217`)`
  - evidence: crates/catalog/src/baseline.sql:218 `kind TEXT NOT NULL DEFAULT 'scan' CHECK (kind IN ('scan', 'upgrade'))`
- L110 [wrong-value] Every baseline.sql line in rows 2.1.1 to 2.1.29 is one line low, because of the header line 2d4cdcc0 added. Also, the current `files_unpark_writes` (rows 2.1.7 and 2.1.29) is now defined by migration v4, with a `WHEN EXISTS (… parked_folder IS NOT NULL)` guard; it is still AFTER UPDATE OF missing.
  - quote: `| 2.1.1 | `files.borders_due` moved from `analysis`, with `files_borders_due` | Built | `baseline.sql:377, 508` | — |`
  - evidence: HEAD baseline.sql: borders_due :378, files_borders_due :509, files_identity :441, folders_path_key :444, files_present_order :506, `folders_present_*` :858–870, file_writes_parked :467, write_parked_folders_root :469, write_parked_folders :267, root_removals :239 (cursor :245), hash_runs :421 and triggers :892–1004, counts :1018, counts_* :1039–1176, log_horizon :1185, status triggers :1212/:1220, files_borders_stamp :1232 and :1282, files_unpark_writes :1250, scan_leases :212–219, CHECK :380, content_gen :375, files_log :410, thumb_epoch :1301, files_unpaired :514, scans :13–18, files :356–381, hashes_owed :225, links_mn :487; migrations/v4_link_triggers_unsorted.sql redefines files_unpark_writes
- L127 [wrong-value] The `unpaired_with_data` count is now at pair.rs:522–535, and :521 is a comment line. Row 3.2.5 (line 208) cites `pair.rs:517–524` for the same statement.
  - quote: `read by `unpaired_with_data` (`pair.rs:521`)`
  - evidence: crates/catalog/src/pair.rs:522 `out.unpaired_with_data = {` ... :526 `SELECT count(*) FROM files INDEXED BY files_unpaired`
- L142 [wrong-value] rebuild.rs grew by about 550 lines in 2d4cdcc0 and its follow-ups, so most of the 2.2 rows' line citations have moved. `write_manifest` is now at :1940.
  - quote: `| 2.2.2 | The manifest, written by `Staged`, and resume by digest | Built | `rebuild.rs:1749` | — |`
  - evidence: crates/catalog/src/rebuild.rs:1940 `fn write_manifest`, :1941 `Staged::create`; :378 `fn digest`
- L143 [wrong-value] The `rebuild_progress` table and its reads and writes have moved. Line 84 is now `BUILDING`, and line 543 is a doc comment.
  - quote: `| 2.2.3 | `rebuild_progress` | Built | `rebuild.rs:84, 543` | — |`
  - evidence: crates/catalog/src/rebuild.rs:92 `CREATE TABLE rebuild_progress(...)` (in REBUILD_TABLES at :90); :564 and :572 read and write it
- L145 [wrong-value] The five rebuild errors are now at error.rs:195–234 and after.
  - quote: ``error.rs:187–226``
  - evidence: crates/catalog/src/error.rs:195 Rebuilding, :202 RebuildBlocked, :209 KeptChanged, :222 NoSpace, :234 OutOfSpace
- L146 [wrong-behavior] Since 2d4cdcc0, `recompute_keys_all` is `#[cfg(test)]`: it is only the oracle's now. The rebuild's copy no longer calls it. It makes its folders' keys a page at a time in `rebuild/folders.rs` (`keys_page`, resumable by its cursor). Row 2.5.5 (line 166) cites the same function as Built production code.
  - quote: `| 2.2.6 | `recompute_keys_all`, paged by folder id | Built | `upgrade.rs:708` | — |`
  - evidence: crates/catalog/src/upgrade.rs:708 `#[cfg(test)]`, :709 `pub(crate) fn recompute_keys_all`; crates/catalog/src/rebuild/folders.rs:96 `pub(super) fn keys_page`; 2d4cdcc0 message: 'lifecycle::recompute_keys and upgrade::recompute_keys_all are now only the oracle's'
- L147 [wrong-value] `restart_without_rows` is now defined at rebuild.rs:1960.
  - quote: `(`restart_without_rows`, `rebuild.rs:1768`)`
  - evidence: crates/catalog/src/rebuild.rs:1960 `fn restart_without_rows(&mut self, m: &mut Manifest, reason: String)`
- L149 [wrong-value] The `copy:borders` step is now at rebuild.rs:1496.
  - quote: `Fold `copy:borders` (`rebuild.rs:1351`)`
  - evidence: crates/catalog/src/rebuild.rs:1496 `self.once(conn, "copy:borders", |tx| {`
- L151 [wrong-value] `DEFERRED` holds ten tables, not two: everything that names a folder or a root.
  - quote: ``DEFERRED` holds `links` and `file_writes``
  - evidence: crates/catalog/src/rebuild.rs:705–716: links, file_writes, roots, root_removals, scans, write_parked_roots, write_parked_folders, folder_failures, scan_requests, notices
- L158 [wrong-value] The stale doc comment naming `crate::rebuild::carry_rows` is now at schema.rs:19. It is still stale, so the row stays Not built.
  - quote: `| 2.2.18 | The doc comment at `schema.rs:16` stops naming `carry_rows` |`
  - evidence: crates/catalog/src/schema.rs:19 `//! copied rows (`crate::rebuild::carry_rows`).`; only `carry_rows_oracle` exists (rebuild.rs:2186)
- L164 [wrong-value] The `bulk` conditions of the two stamp triggers are now at baseline.sql:1274 and :1283. Row 2.6.4 (line 183) cites the same stale lines.
  - quote: ``upgrade.rs:436`; `baseline.sql:1273, 1282``
  - evidence: crates/catalog/src/baseline.sql:1274 `WHEN old.pending = 0 AND new.pending <> 0 AND (SELECT bulk ...` ; :1283 `WHEN old.borders_due IS NOT 1 AND new.borders_due = 1 AND (SELECT bulk ...`
- L165 [wrong-value] `skip_while_upgrading` is now at error.rs:358.
  - quote: `| 2.5.4 | `skip_while_upgrading` | Built | `error.rs:348` | — |`
  - evidence: crates/catalog/src/error.rs:358 `pub fn skip_while_upgrading<T>`
- L168 [wrong-value] The `scan_leases` id comment naming the upgrade's lease is now at baseline.sql:213.
  - quote: `| 2.5.7 | The upgrade lease is its `scan_leases` row, with `kind = 'upgrade'` | Built | `baseline.sql:212` | — |`
  - evidence: crates/catalog/src/baseline.sql:213 `id INTEGER PRIMARY KEY, -- the walk's scans row; -1 for the upgrade's lease`
- L180 [wrong-value] `CREATE TABLE counts` is now at baseline.sql:1018.
  - quote: `| 2.6.1 | The `counts` row and its 14 triggers | Built | `baseline.sql:1017` | — |`
  - evidence: crates/catalog/src/baseline.sql:1018 `CREATE TABLE counts(`
- L190 [wrong-value] `FRAMES_RAM` is now at walk.rs:124.
  - quote: ``walk.rs:88` (`FRAMES_RAM` = 16,384)`
  - evidence: crates/scan/src/walk.rs:124 `pub(crate) const FRAMES_RAM: usize = 16_384;`
- L192 [wrong-value] The module declarations now span lib.rs:63–80.
  - quote: ``scan/src/lib.rs:62–76``
  - evidence: crates/scan/src/lib.rs:63 `mod error;` … :80 `mod walk;`
- L194 [missing-symbol] `a_nearer_offer_drops_the_farthest_inline_listings_held` no longer exists. It was renamed with 3.1.4b, like the third test, but the row marks only the third as renamed.
  - quote: `Tests `a_nearer_offer_drops_the_farthest_inline_listings_held`, `a_farther_offer_drops_nothing`, `a_small_look_ahead_drops_far_listings_and_judges_as_the_walk_alone` (renamed with 3.1.4b)`
  - evidence: rg finds no `a_nearer_offer_drops_the_farthest_inline_listings_held` in crates/scan; `a_nearer_offer_drops_the_farthest_inline_listing_and_parks_its_folder` exists (cited in 3.1.4b)
- L199 [wrong-value] `temp.scan_skips` is now created at roots.rs:549. Row 3.3 (line 209) cites the same table at :495.
  - quote: `Skips already go to `temp.scan_skips` (`roots.rs:495`)`
  - evidence: crates/catalog/src/roots.rs:549 `CREATE TEMP TABLE IF NOT EXISTS scan_skips(...)`
- L201 [wrong-value] The test that a reparse (cloud placeholder) file keeps its row is now at tests.rs:185.
  - quote: `the walk keeps the row (`scan/src/tests.rs:179`)`
  - evidence: crates/scan/src/tests.rs:185 `fn a_reparse_file_keeps_its_row_and_gets_no_content()`
- L205 [wrong-value] `SkipCover` is now at subtree.rs:316 and `reference_pair` at pair.rs:2376.
  - quote: ``subtree.rs:313`; `pair.rs:2201``
  - evidence: crates/catalog/src/subtree.rs:316 `pub(crate) struct SkipCover`; crates/catalog/src/pair.rs:2376 `fn reference_pair(`
- L206 [wrong-value] The call to `pair_after_scan_stoppable` is now at walk.rs:2359.
  - quote: `| 3.2.3 | The scan calls the stoppable pairing with its stop check | Built | `walk.rs:1429` | — |`
  - evidence: crates/scan/src/walk.rs:2359 `match lease.pair_after_scan_stoppable(Coverage { complete, skipped: &skipped }, &|| ctl.stop_requested())`
- L209 [wrong-value] Every roots.rs citation in row 3.3 has moved.
  - quote: `paged sweep (`FolderPages` and `SkipMerge`, `roots.rs:656`); `sweep_ledger` (:648) and `write_marks` (:623); oracle `reference_mark_missing` (:1466); skips with a `failure` flag in `temp.scan_skips` (:495); per-row marks tagged `roots.mark_missing` (:634)`
  - evidence: crates/catalog/src/roots.rs:689–690 SkipMerge/FolderPages; :792 fn sweep_ledger; :764 fn write_marks; :1695 fn reference_mark_missing; :549 scan_skips; :777 write_tag("roots.mark_missing")
- L211 [wrong-value] removal.rs grew about 275 lines in 00e13c0d, and the line citations in rows 3.4.1 to 3.4.8 have all moved.
  - quote: ``removal.rs:142`, `:431``
  - evidence: crates/catalog/src/removal.rs: :173 hide_pages, :497 drive_one, :216 removal.hide tag, :123 DELETE_LINKS, :132 DELETE_UNLINKED, used at :573–574, :402 discard_removal, :792 delete_empty_folders, :765 finish_folders, :355 removal_files_of, :293 adopt_hidden_folders; root_removals.cursor baseline.sql:245
- L217 [status-stale] `removal_files_of` is now one statement over the removals' key ranges (D-7, 00e13c0d). It reads no folder-id list and no per-marker count, so that part of 3.4.7 is built. `temp_leftovers()` is still unpaged, and `under_marker` still reads every marker per call (`removal_markers()`). Even at the record commit, the old code read every folder id into a Vec and ran one count over all of them, not one count per marker.
  - quote: `| 3.4.7 | `removal_files_of` as one query; `temp_leftovers()` paged; `under_marker` reads one marker per call | Not built | `removal_files_of` (`removal.rs:296`) runs one `count(*)` per marker;`
  - evidence: crates/catalog/src/removal.rs:352–377: one `SELECT count(DISTINCT file_id) FROM links WHERE folder_id IN (SELECT id FROM folders WHERE <ranges>)`; git log -S on that statement → 00e13c0d; removal.rs:396 `self.removal_markers()?.iter().any(...)`; :446–457 temp_leftovers collects into a Vec
- L220 [wrong-value] `spill_outbox` is now at pair.rs:560. `OUTBOX_SPILL` is defined at pair.rs:56; `types.rs:144` is `SWEEP_BATCH`, not `OUTBOX_SPILL`.
  - quote: `| 3.5.1 | `spill_outbox` past `OUTBOX_SPILL` (= `SWEEP_BATCH`, 1,000) into `temp.pair_outbox` | Built | `pair.rs:555`; `types.rs:144` | — |`
  - evidence: crates/catalog/src/pair.rs:560 `fn spill_outbox`; :56 `pub(crate) const OUTBOX_SPILL: usize = SWEEP_BATCH;`; crates/catalog/src/types.rs:144 `SWEEP_BATCH: usize = 1000`
- L221 [wrong-value] `drain_pair_outbox` is now at pair.rs:597. It still takes `&AtomicBool`.
  - quote: `| 3.5.2 | `drain_pair_outbox` in pages | Built | `pair.rs:592`;`
  - evidence: crates/catalog/src/pair.rs:597 `pub fn drain_pair_outbox(&self, stop: &AtomicBool, forget: impl FnMut(&[FileId]))`
- L222 [wrong-value] `after_pairing` is now at passes.rs:127, and its `forget_many` call is at :153.
  - quote: ``library/src/passes.rs:94``
  - evidence: crates/library/src/passes.rs:127 `pub(crate) fn after_pairing`; :153 `inner.shared.thumbs.forget_many(page)`
- L227 [wrong-value] Several citations in row 3.7 have moved.
  - quote: ``prune_files_log` (`lifecycle.rs:557`), with `LOG_KEEP` 1,000,000 and `LOG_PRUNED_TO` 512,000 (:546, :548); called after a walk from the Scans pass (`library/src/passes.rs:171`); the `files_log` comment (`baseline.sql:407`)`
  - evidence: crates/catalog/src/lifecycle.rs:559 `pub fn prune_files_log`, :548 LOG_KEEP, :550 LOG_PRUNED_TO; crates/library/src/passes.rs:219 `cx.catalog.prune_files_log()`; baseline.sql:408 is the files_log prune comment
- L238 [wrong-value] `OwedWalk` is now at cursors.rs:206, and the `key_probe` field at :146.
  - quote: ``OwedWalk` (`cursors.rs:195`), its ExtSort path and `key_probe` (`cursors.rs:145`)`
  - evidence: crates/catalog/src/cursors.rs:206 `struct OwedWalk {`; :146 `key_probe: String,`
- L240 [wrong-value] `failures_among` is now at cursors.rs:316. The bulk-conditioned `files_borders_stamp` is created at baseline.sql:1282.
  - quote: `(`Cursor::failures_among`, `cursors.rs:250`) and a flush at each end; `files_borders_stamp` stamps `changed` and `seq` (`baseline.sql:1281`)`
  - evidence: crates/catalog/src/cursors.rs:316 `pub fn failures_among`; baseline.sql:1282 `CREATE TRIGGER files_borders_stamp`
- L244 [wrong-value] The baseline lines have moved by one. The live definition of the unpark triggers is now migration v4, which adds a `WHEN EXISTS` guard.
  - quote: `| 4.3.3 | The unpark trigger clears `parked_folder`; `file_writes_next` is dropped; the recheck index exists | Built | `baseline.sql:1249`; `baseline.sql:458` |`
  - evidence: baseline.sql:1250 files_unpark_writes; :459 the `file_writes_next is dropped` comment; :1245 write_parked_roots_recheck; crates/catalog/src/migrations/v4_link_triggers_unsorted.sql redefines files_unpark_writes, links_unpark_writes, links_unpark_writes_new
- L251 [wrong-value] The test is in pg-writeback (`crates/writeback/src/file.rs`), not pg-platform. It was already there at fe136ad9 and at 4f6db808.
  - quote: ``a_gigabyte_copies_and_hashes_in_a_bounded_working_set` (`pg-platform`, ignored)`
  - evidence: crates/writeback/src/file.rs:252–253 `#[ignore = "writes 1 GB of scratch; run with --ignored"] fn a_gigabyte_copies_and_hashes_in_a_bounded_working_set`; crates/writeback/Cargo.toml name = "pg-writeback"; git grep at fe136ad9 → crates/writeback/src/file.rs:241
- L255 [wrong-value] `CACHE_VERSION` is now at versions.rs:54.
  - quote: `| 4.4.3 | `CACHE_VERSION` 1 | Built | `model/src/versions.rs:52` | — |`
  - evidence: crates/model/src/versions.rs:54 `pub const CACHE_VERSION: i64 = 1;`
- L258 [wrong-value] The 1,024-victim step constant is at writer.rs:124.
  - quote: `| 4.5.1 | K-way eviction over `entries_height_lru`, 1,024 victims per step | Built | `writer.rs:38` | — |`
  - evidence: crates/thumbcache/src/writer.rs:124 `const EVICT_STEP_VICTIMS: usize = 1024;`
- L260 [wrong-value] The test of the inbox cap on `PutOne` is now at writer.rs:1104.
  - quote: ``writer.rs` (the test near :935)`
  - evidence: crates/thumbcache/src/writer.rs:1104 `fn the_queued_puts_are_capped_and_the_oldest_go_first()`; PUT_ONE_BYTES_MAX cap at :146–167
- L263 [wrong-value] `thumb_walk_page` is now at work.rs:176.
  - quote: ``work.rs:170` (`thumb_walk_page`)`
  - evidence: crates/catalog/src/work.rs:176 `pub fn thumb_walk_page`
- L264 [wrong-value] `thumb_failures_among` is now at work.rs:214, and the `meta.full_memo` write at thumbcache writer.rs:806–811.
  - quote: ``work.rs:207`; `thumbcache/src/writer.rs:647``
  - evidence: crates/catalog/src/work.rs:214 `pub fn thumb_failures_among`; crates/thumbcache/src/writer.rs:806 doc, :811 `INSERT OR REPLACE INTO meta(key, value) VALUES ('full_memo', ?1)`
- L265 [wrong-value] The spilling `bad` list is the `Bad` type at pending.rs:399, used from :212. Line 857 no longer points at it.
  - quote: ``thumbs/src/pending.rs:857``
  - evidence: crates/thumbs/src/pending.rs:399 `struct Bad {`, :212 `let mut bad = Bad::new(sort_root(catalog), rows);`
- L267 [wrong-value] `since.filter` is now at work.rs:95, inside `thumb_candidates` (:84).
  - quote: ``since.filter` (`work.rs:91`)`
  - evidence: crates/catalog/src/work.rs:95 `let since = since.filter(|&c| c <= seq);`
- L271 [wrong-value] The `needed: Option<usize>` field is now at thumbs lib.rs:190.
  - quote: `| 4.7.1 | `needed` is an `Option`; every end writes failures and, when complete, the checkpoint | Built | `thumbs/src/lib.rs:101` | — |`
  - evidence: crates/thumbs/src/lib.rs:190 `pub needed: Option<usize>,`
- L281 [wrong-value] The status-crossing triggers are now at baseline.sql:1212 and :1220. Row 6.5.6 (`baseline.sql:432, 434`, now :433, :435) and row 7.1.1 (`baseline.sql:368–369`, now :369–370) have the same one-line drift.
  - quote: `| 6.5.2 | Status-crossing triggers | Built | `baseline.sql:1211, 1219` | — |`
  - evidence: baseline.sql:1212 hash_runs_status_up, :1220 hash_runs_status_down, :433 analysis_file_hash, :435 analysis_pixel_hash, :369 seq, :370 changed
- L334 [missing-symbol] No function `recent_errors` exists. The function is `recent_write_errors`; `recent_errors_are_the_newest_in_a_fixed_order` is only the name of its test.
  - quote: `- `recent_errors` returns the latest errors first (`crates/catalog/src/queue.rs`, part of 4.3).`
  - evidence: crates/catalog/src/queue.rs:255 `pub fn recent_write_errors(&self, limit: usize)`; :847 test `recent_errors_are_the_newest_in_a_fixed_order` calls `c.recent_write_errors(5)`
- L347 [status-stale] `just lint` has run and passed since fe136ad9: 863b3550 (2026-12-03) and 7b9b2a3d (2026-12-09). Parts of `check-linux` ran too: 07cdf443 (2026-12-08) records lint, cargo-deny and both module scans passing on Linux, and 515245ba fixed the Python tests the Linux check runs.
  - quote: `- Not run since `fe136ad9`: `just lint` and `check-linux`.`
  - evidence: git merge-base --is-ancestor fe136ad9 863b3550 is true; commit messages of 863b3550 ('Lint: clippy, rustdoc, boundaries, Markdown and feature coverage pass'), 7b9b2a3d ('Lint: the first-import work passes just lint'), 07cdf443 ('On Linux, lint, cargo-deny and both module scans pass; the workspace tests have not run there since')
- L349 [wrong-value] The gigabyte test is in pg-writeback's `file::tests` (`crates/writeback/src/file.rs`), not pg-platform. The audio test is in pg-platform, as stated.
  - quote: ``pg-platform` (`audio::tests::a_missing_client_configuration_is_reported`, `file::tests::a_gigabyte_copies_and_hashes_in_a_bounded_working_set`)`
  - evidence: crates/writeback/src/file.rs:253; crates/platform/src/audio.rs:137
- L410 [wrong-behavior] Since 2d4cdcc0 (2026-12-08), the baseline is frozen at version 1, and every layout change is a migration. `MIGRATIONS` has three entries (v2 placeholder_marks, v3 deferred_ddl, v4 link triggers). A catalog of an earlier version is copied aside and migrated in place, not rebuilt. `RELEASED` is still empty.
  - quote: `- **The schema is edited in place until the first release.** `RELEASED` is empty (`crates/catalog/src/classify.rs`),   `MIGRATIONS` is empty, and there is no back-compat (`docs/plans/HEADLESS_SESSION_PLAN.md`, decisions): a catalog made by   an older build is carried by a rebuild or made again.`
  - evidence: crates/catalog/src/baseline.sql:3–4 'Frozen at version 1: each change after it is a migration (`schema::MIGRATIONS`, their SQL in `migrations/`), so a catalog of an earlier version is migrated in place, not rebuilt.'; crates/catalog/src/schema.rs:95–102 MIGRATIONS with three entries; crates/catalog/src/classify.rs:12 `RELEASED: &[i64] = &[]`; 2d4cdcc0 message (D-11)
- L426 [wrong-value] The table also has `volume` and `kind` columns. `kind` is the D16 addition this same bullet describes.
  - quote: ``scan_leases(id, root, holder,   heartbeat)``
  - evidence: crates/catalog/src/baseline.sql:212–219: id, volume, root, holder, heartbeat, kind
- L441 [broken-link] docs/plans/ADAPTIVE_READERS_PLAN.md was deleted in 89bd8f23 (2026-11-28). That commit says live docs should cite its last revision, `0268efdd:docs/plans/...`.
  - quote: `- **No memory caps** (2026-11-25; `docs/plans/ADAPTIVE_READERS_PLAN.md`).`
  - evidence: git ls-files docs/plans/ADAPTIVE_READERS_PLAN.md → nothing; git log --diff-filter=D → 89bd8f23 'Close the adaptive readers plan: delete it, keep its results'; git cat-file -e 0268efdd succeeds
- L509 [contradiction] The identity set (`temp.scan_ids`) was removed on 2026-12-08 (row 3.1.2, e052e396). The walk keeps no identity set, so the target bound should not list one.
  - quote: `The seen set and the identity set are temp tables on disk     (about 30-45 B per entry).`
  - evidence: row 3.1.2 (line 191); grep finds no `scan_ids` in crates; doc line 1193 '*2026-12-08 (row 3.1.2):* the walk keeps no identity set'
- L510 [contradiction] Rows 1.6.11 and 3.1.6 say a spilled frame holds its name, with a worst case of 43 + 2·units bytes, so any frame with a name of more than a few units is over 20 B. 8-20 B per frame does not match the codec as built.
  - quote: `Frames spill only above 16K pending subfolders, at 8-20 B per frame.`
  - evidence: crates/spill/src/codec.rs:16 'a worst frame is 43 + 2·units bytes'; rows 1.6.11 and 3.1.6
- L512 [wrong-behavior] Since 3.1.4c, a folder's first listing stops at the first kept entry past `INLINE_ENTRIES` (16,384). Only the relist reads the whole folder, so the folder is not listed in full twice.
  - quote: `A folder with more than 16K entries is listed twice.`
  - evidence: row 3.1.4c (line 196): 'gather stops at the first kept entry past INLINE_ENTRIES (Gathered::Overflow)… the first listing reads the bound plus one entry'; crates/scan/src/walk.rs:118 INLINE_ENTRIES = 16_384

**Owner decisions:**

- {"line":159,"question":"Is D1 (in-place baseline edits until the first release, and RebuildCarry for any other layout) superseded by 2d4cdcc0's frozen baseline? And does 2.3 stay 'Deferred' now that the migration chain is in use before release?","context":"2d4cdcc0 froze baseline.sql at version 1 and added three Sql migrations (v2–v4). An older catalog is now migrated in place. Row 2.3 still cites only 'RELEASED is empty (classify.rs:12)', which is still true. §1.2 (lines 410–413) and D1 (line 1067) still describe in-place baseline edits. The RebuildTable and Shadow step kinds are still unbuilt."}
- {"line":36,"question":"Pre-2.8 (MFT 1.13): does the 2026-12-07 approval recorded in VOLUME_OFFLINE_PLAN row 11.11 cover this windowed screenshot run? If so, both this row and MFT row 1.13 should drop 'needs your OK'.","context":"VOLUME_OFFLINE_PLAN.md:110 says 'Approved on 2026-12-07 (\"you can run windowed\"); not yet run'. NTFS_MFT_SCAN_PLAN.md:34 (1.13) and this row still say the windowed run needs approval."}
- {"line":214,"question":"Should row 3.4.4 still describe a discard as one transaction, now that removal_files_of has moved to key ranges? Or is a paged, resumable discard (root_removals.discard) still the chosen design?","context":"discard_removal (removal.rs:402–443) still reads the folder ids and files into Vecs and deletes in one durable transaction. Only removal_files_of was converted to key ranges (D-7, 00e13c0d), so the row's state stays Not built unless the design changed."}

## BOUNDED_MEMORY_PLAN.md 1760-2359

agent a55ab0a98e7ffe0fb

**Summary:** Lines 1760-2359 are moderately stale. The Phase 7 text predates the 2026-12-05 desktop crate split, so its desktop paths are wrong. It still lists as future work things that are already built: files_log with its triggers, log_horizon, prune_files_log and the duplicate-status stamps (7.1), and moving the saved views and add_folder off the GUI thread (D33). Several code facts have drifted: Entry is 80 B, `pending` is keyed by LinkId, to_i32 and folders.match_key are gone, FOLDER_COUNTS now reads links, and the walk loop moved to walk.rs/frames.rs. Sections 5-8 are mostly accurate.

- L1775 [renamed-or-moved] The desktop crate was split into area crates. Only shell.rs is still in crates/desktop/src.
  - quote: ``crates/desktop/src/{gallery/*, shell.rs, rows.rs, folders.rs, picker.rs, worker.rs, library.rs}``
  - evidence: Commit 1aa9ab10 (2026-12-05, 'Split the desktop app into area crates'). git ls-files shows crates/desktop-gallery/src/gallery/*, crates/desktop-core/src/rows.rs, crates/desktop-core/src/worker.rs, crates/desktop-library/src/folders.rs, crates/desktop-library/src/library.rs and crates/desktop-shared/src/picker.rs. crates/desktop/src has only shell.rs, lib.rs, test_hooks.rs and bridges/.
- L1783 [status-stale] Most of what this sentence says 7.1 still has to add is already built: `files_log` (link-keyed), its triggers (named `links_listing_changed` for renames and `links_removed_log` for removals, not `files_removed`/`files_renamed`), the `log_horizon` seed, `prune_files_log` and the duplicate-status stamps. Of the seeds, only `view_epoch` is missing. The plan's own Status rows 7.1.2, 2.1.6 and 3.7 already say these are Built.
  - quote: `This step also adds `files_log` with the `files_removed` and `files_renamed` triggers, the `log_horizon` and `view_epoch` seeds, `prune_files_log` (3.7), the duplicate-status stamps (6.5)`
  - evidence: crates/catalog/src/baseline.sql:410 (CREATE TABLE files_log(seq, link_id, kind)), :753-762 (links_listing_changed logs 'renamed'), :765-769 (links_removed_log logs 'removed'), :1185 (log_horizon seed), :1204-1225 (hash_runs_status_up/down, 'Duplicate-status stamps (6.5, D27)'); crates/catalog/src/lifecycle.rs:559 (prune_files_log). `git grep view_epoch -- crates` finds nothing. files_log was added in e8b2db6e (2026-11-28) and prune_files_log in 8689275a (2026-12-01).
- L1780 [contradiction] Only `files_seq` exists as an index. The `files_changed` index is already dropped, as the next sentence itself says (CATALOG_SIZE_PLAN D2). The entries are links, and `links.changed` is the column that stamps an entry's place, name and presence.
  - quote: ``files.changed`, `files.seq`, their indexes and the stamping triggers exist`
  - evidence: crates/catalog/src/baseline.sql:500 `CREATE INDEX files_seq ON files(seq);`. There is no index on `changed` in baseline.sql. links.changed is at baseline.sql:402 and is stamped by links_listing_changed (:753).
- L1804 [wrong-value] An Entry is 80 bytes, not 56. It grew when content_gen, turns_queued and volume were added.
  - quote: `` Today `list_grid` builds a `Vec<Entry>` (56 B per entry) ``
  - evidence: crates/model/src/grid.rs:76 `const _: () = assert!(size_of::<Entry>() == 80, ...)`. The module doc at grid.rs:1 says 'Entry, 80 bytes'. The size assert dates from 7a607430 (2026-12-03); the doc line is from ecfa5ca4 (2026-11-25).
- L1805 [status-stale] An entry is already a link: the links model has landed. `links_order` is not built yet. Today the grid reads in name order through `links_mn`.
  - quote: `After the MFT plan's step 1 an entry is a link, and a run is built over `links_order`.`
  - evidence: crates/model/src/grid.rs:20-26 ('An entry is a link', the `link: LinkId` field). crates/catalog/src/browse/read/grid.rs:202 and :278 read through `links_mn`. baseline.sql:487 `CREATE INDEX links_mn ON links(mid, missing, path_name_key(name))`. There is no links_order index. Plan Status Pre-2.5 says 'links_order ... Not built' and row 7.4 says 'the links model is in place'.
- L1850 [wrong-value] The client grid keys `pending` by link, not by file. It also holds `bordered: BTreeMap<FileId, usize>`, and a second whole list in `reloading` while edited files are re-read. The sentence leaves both out.
  - quote: ``pending: BTreeMap<FileId, usize>``
  - evidence: crates/client/src/grid.rs:216 `pending: BTreeMap<LinkId, usize>`, :210 `bordered: BTreeMap<FileId, usize>`, :202 `reloading: Option<Reloading>` (Reloading holds `entries: Vec<Entry>`, :171-174).
- L1882 [renamed-or-moved] rows.rs moved to crates/desktop-core/src/rows.rs. `to_i32` no longer exists: it was removed from shell.rs on 2026-11-26. rows.rs now also has `qt_int_exact`. The gallery model's `row_count` and `set_current_item` are in crates/desktop-gallery.
  - quote: `Today rows cross as `int` (`crates/desktop/src/rows.rs` `to_row` and `qt_int`, `crates/desktop/src/shell.rs` `to_i32`, the model's `row_count` and `set_current_item(i32)`)`
  - evidence: crates/desktop-core/src/rows.rs:36 (to_row), :41 (qt_int), :47 (qt_int_exact). `git grep 'fn to_i32' -- crates` finds nothing; it was removed in 94c4dec0 (2026-11-26). crates/desktop-gallery/src/gallery/model.rs:97 (row_count) and :378 (set_current_item(i32)).
- L1910 [status-stale] `to_i32` is already gone, so only `qt_int` (and the newer `qt_int_exact`) are left to delete.
  - quote: ``to_i32` and `qt_int` are deleted; i32 conversions that remain carry a `qt-edge-bound` reason.`
  - evidence: `to_i32` was removed from crates/desktop/src/shell.rs in 94c4dec0 (2026-11-26). crates/desktop-core/src/rows.rs:41 and :47 define qt_int and qt_int_exact.
- L1915 [wrong-behavior] The list of users is incomplete. LogPanel.qml, InboxPanel.qml (twice) and LibraryPanel.qml also use WheelListView. So line 1776's 'WheelListView.qml is deleted' would break those panels unless they move too.
  - quote: ``WheelListView.qml` is used today by `GalleryGrid.qml`, `FolderTree.qml` and `FolderPickerDialog.qml`.`
  - evidence: crates/desktop-library/qml/LogPanel.qml:327, crates/desktop-shared/qml/InboxPanel.qml:140 and :318, and crates/desktop-shared/qml/LibraryPanel.qml:71 all instantiate `WheelListView {`. They have done so since 2a472613/a760ac6b/67cd3511 (2026-11-10), before this line was written (ecfa5ca4, 2026-11-25).
- L1919 [renamed-or-moved] The folder tree's Qt model moved to the desktop-library crate.
  - quote: `the Qt model (`crates/desktop/src/folders.rs`)`
  - evidence: crates/desktop-library/src/folders.rs (row_count at :179); there is no crates/desktop/src/folders.rs (split in 1aa9ab10).
- L1922 [wrong-behavior] `FOLDER_COUNTS` no longer reads the files index. It counts present links per folder from `links` (through `links_fm`). The 53.6 s figure measured an earlier whole-files query, but the text presents it as the current query's cost. The Status row 7.11 already notes this.
  - quote: `took 53.6 s   cold, scanning the whole files index for the present-file counts`
  - evidence: crates/catalog/src/browse/read/tree.rs:8-13: 'Counted from the `links_fm` index alone', `SELECT folder_id, count(*) AS n FROM links WHERE missing = 0 GROUP BY folder_id`. Plan Status row 7.11 (line 303): 'The 53.6 s cold figure is from an earlier whole-files query and is not re-measured'.
- L1930 [renamed-or-moved] The picker moved to desktop-shared. It still calls folders_in on the GUI thread.
  - quote: `Today `pg_platform::dir::folders_in` runs on the GUI thread (`crates/desktop/src/picker.rs`).`
  - evidence: crates/desktop-shared/src/picker.rs:106 and :197 call `pg_platform::dir::folders_in`. There is no crates/desktop/src/picker.rs.
- L1933 [renamed-or-moved] edits.rs moved to desktop-gallery. `cut_borders` takes a second argument, `confirmed: bool`.
  - quote: `` Today the ids come from the client's entries (`crates/desktop/src/gallery/edits.rs`) and go to `save_crops` and `cut_borders(Vec<FileId>)` (`crates/app/src/library.rs`). ``
  - evidence: crates/desktop-gallery/src/gallery/edits.rs:301-339 (borders_found from self.grid.files). crates/app/src/library.rs:344 and :624 `pub fn cut_borders(&self, ids: Vec<FileId>, confirmed: bool)`. `confirmed` was added in 724a8820 (2026-11-14).
- L1940 [status-stale] worker.rs moved to desktop-core. `save_view` and `delete_view` already run on the window-writes thread (`change_views` -> `worker::run`). `add_folder` runs on its own 'add folder' thread. Of the writes listed, only `remove_folder` is still on the GUI thread (crates/desktop-library/src/library.rs). The same names repeat at line 1941 ('It gains the remaining GUI-thread writes (`save_view`, `delete_view`, `add_folder`, `remove_folder`)'), which is stale for the same reason.
  - quote: `Ratings, turns, border marks and settings go through the window-writes thread (`crates/desktop/src/worker.rs`). Still on the GUI thread: `save_view` and `delete_view` (`crates/desktop/src/shell.rs`), `add_folder` and `remove_folder` (`crates/desktop/src/library.rs`)`
  - evidence: crates/desktop/src/shell.rs:547-575: save_view/delete_view call change_views, which runs `worker::run(...)`. This was moved in 3ee33730 (2026-11-28). crates/desktop-library/src/library.rs:397-410: add_path spawns a thread named "add folder" (5df4f7c4, 2026-12-06). library.rs:464-465: remove_folder_at calls `app::get().library().remove_folder` on the window's thread. crates/desktop-core/src/worker.rs holds the window-writes thread.
- L1997 [status-stale] Two more generators exist. `pg_scan::synthetic` is a synthetic folder-tree listing for the benches. `crates/bench/examples/first_import_probe.rs` walks a synthetic E:-shaped tree into a fresh catalog. Also, synthetic_library.py is not capped at 200K: 200,000 is its `large` profile's default.
  - quote: `Today the only generators are the hand-listed   fixture rows and `tools/profiling/synthetic_library.py`, which writes real image files (up to 200K).`
  - evidence: crates/scan/src/synthetic.rs:1-2 (added e634c836, 2026-11-11). crates/bench/examples/first_import_probe.rs:1-8 (added eed7b881, 2026-12-09). tools/profiling/synthetic_library.py:3-4 (`--profile large # 200,000 files`; --folders and --per-folder are free options).
- L1998 [missing-symbol] `folders.match_key` no longer exists. The catalog-size work replaced it with `folders.mid` -> `mfolders.key`.
  - quote: `"`folders.path_key` and   `folders.match_key` are immutable"`
  - evidence: crates/catalog/src/baseline.sql: CREATE TABLE folders has path_key and mid but no match_key, and `CREATE TABLE mfolders(id INTEGER PRIMARY KEY, key BLOB NOT NULL UNIQUE)`. `git log -S match_key -- crates/catalog/src/baseline.sql` shows its removal in d7c09621 (2026-11-26).
- L2003 [status-stale] `no_memory_temp` is already built. It lives in tools/boundaries.py, which tools/lint.py runs. The plan's own Status row 8.3.1 says Built, but the 8.3 step still lists it as a lint to add.
  - quote: ``pending_now` and `taken_now` usage; `no_memory_temp`; no bare `unchecked_transaction` for a read outside a   tagged read. They join `tools/lint.py`.`
  - evidence: tools/boundaries.py:450 ('Temporary storage is on disk (plan §1.1, `no_memory_temp`)'). tools/lint.py:90-92 runs boundaries.py. Plan Status row 8.3.1 (line 316): Built.
- L2120 [renamed-or-moved] The walk loop and its frame stack are no longer in lib.rs, which is now a 92-line module root. The walk pops and pushes through `Frames` in crates/scan/src/walk.rs, and the LIFO stack with its spill is in crates/scan/src/frames.rs.
  - quote: `(`stack.pop` and `stack.push` in the walk loop, `crates/scan/src/lib.rs`)`
  - evidence: crates/scan/src/walk.rs:1679 `self.frames.push(...)` and :2210 `walker.frames.pop(&pool)`. crates/scan/src/frames.rs:1 ('The walk's pending frames ... last in, first out'). `wc -l crates/scan/src/lib.rs` = 92, with only mod/pub use lines.
- L2154 [contradiction] This does not match 7.8's figure for the same geometry. There, the densest case (aspect 0.05) holds up to 127,368 items at 7680×4320, with a capacity bound of about 127,700. 'Delegates per row' cannot be 171K either: at W 7680, T 60, aspect 0.05 and spacing 4, a row holds about 7684/7 ≈ 1,100 cells. Either the figure or what it counts is stale.
  - quote: `up to about 171K cells at 7680 px, T 60, 1:20 strips`
  - evidence: Plan lines 1870-1872 (7.8 window size: 127,368 measured, bound about 127,700). Line 1842 (density 17.15 items/px at W 7680). crates/client/src/layout.rs:10 (GAP 4.0) and :26 (clamp 0.05..20). crates/model/src/size.rs:10 (ROW_HEIGHT 60..=800).
- L2172 [contradiction] The §1.3 decision index lists only D1-D38. It lists no landing place for Q3, Q4, Q6, Q10, Q-T4, Q-G1, Q-S1, Q-S6, Q-N1, Q-N2 or Q-N3. Only this paragraph lists them.
  - quote: `the §1.3 index lists where each one lands:`
  - evidence: Plan lines 452-497: the §1.3 index has entries D1 to D38 only, then 'Every other open question takes the recommended option'.
- L2338 [renamed-or-moved] The kept oracle is the constant `NEXT_READY_REFERENCE`, not a `NEXT_READY` symbol.
  - quote: `**Write-back:** the old `NEXT_READY`.`
  - evidence: crates/catalog/src/queue.rs:474 `const NEXT_READY_REFERENCE: &str = ...`; :1041 'The old single query of Catalog::next_write (NEXT_READY_REFERENCE)'.
- L2354 [renamed-or-moved] lib.rs is only the module root (92 lines). The scanner the journal pass changes is in walk.rs, frames.rs and run.rs.
  - quote: ``crates/scan/src/lib.rs` and `journal.rs` (new)`
  - evidence: `wc -l`: crates/scan/src/lib.rs 92, walk.rs 2606, run.rs 480. lib.rs holds only mod declarations and re-exports (`pub use run::{check_folder, scan}`).
- L1905 [other] The sentence is written as current fact, but it is the target. Today the version QML sees is the gallery model's `revision`, an `i32` property, incremented with an unchecked `+ 1`.
  - quote: `versions are `u64` in Rust, cross as `i64` with a checked conversion, and QML's `real` holds them   exactly up to 2^53.`
  - evidence: crates/desktop-gallery/src/bridges/gallery_bridge.rs:63 `#[qproperty(i32, revision, ...)]`; crates/desktop-gallery/src/gallery/model.rs:392 `let revision = self.revision + 1;`.

**Owner decisions:**

- {"line":2220,"question":"Q-W1 and Q-W2 are already built with the recommended values: WAL_CEILING 512 MiB and PROBE_WAIT 5 s. Should they be closed as decided and moved out of the open questions?","context":"crates/catalog/src/batch.rs:39 `pub(crate) const WAL_CEILING: u64 = 512 * 1024 * 1024;` crates/writeback/src/prober.rs:34 `PROBE_WAIT: Duration = Duration::from_secs(5)`. §7 still lists both as open."}
- {"line":2222,"question":"Q-S2 (a) says the count is O(that root's unpaired rows). The built form reads every library-wide unpaired row (`files_unpaired ON files(id)`). Should Q-S2 be closed as built, or should the index be narrowed to per-root?","context":"Plan line 1280 already records the gap. crates/catalog/src/baseline.sql:514 `CREATE INDEX files_unpaired ON files(id) WHERE unpaired = 1`; crates/catalog/src/pair.rs:519-526."}
- {"line":1941,"question":"D33/7.15: `add_folder` now runs on its own 'add folder' thread, not the window-writes FIFO, and the saved views already use the FIFO. Should 7.15 still route `add_folder` through the FIFO with a commit-stamp ack, or accept the dedicated thread and leave only `remove_folder` to move?","context":"crates/desktop-library/src/library.rs:397-410 (add_path spawns a thread named \"add folder\", 5df4f7c4) and :464 (remove_folder_at on the window's thread); crates/desktop/src/shell.rs:547-575 (views on worker::run)."}
- {"line":1776,"question":"WheelListView.qml is also used by LogPanel.qml, InboxPanel.qml and LibraryPanel.qml. Should those panels move to WindowView too, or should WheelListView stay for non-grid lists, so that it is not deleted as line 1776 says?","context":"crates/desktop-library/qml/LogPanel.qml:327; crates/desktop-shared/qml/InboxPanel.qml:140, :318; crates/desktop-shared/qml/LibraryPanel.qml:71."}

## BOUNDED_MEMORY_PLAN.md 613-1181

agent ae36379db7954a8c2

**Summary:** Lines 613-1181 have drifted a lot. 2d4cdcc0 froze the baseline at version 1 and added a migration chain before any release, which contradicts D1, 2.1's heading and D36. Several 'today' descriptions are out of date: D24's constraint list, files.order_key, files_present/files_order/files_mn, the unpark trigger, the rebuild function names, the Patience loop and Control's methods. D3 and D4 name the wrong crates and roles, the codec's worst case is 43 + 2·units, not 27, one link (ADAPTIVE_READERS_PLAN.md) is broken, the 2.7 desktop file paths moved in the crate split, and several cited baseline.sql line numbers are off. Three claims are false outright: the tree reading folders.present, the import total adding failed_retryable, and the compile-option test pinning TEMP_STORE.

- L1067 [contradiction] Since 2d4cdcc0 (2026-12-08) the baseline is frozen at version 1, and every schema change is a migration, even though nothing has been released yet. MIGRATIONS has three steps: v2_placeholder_marks, v3_deferred_ddl and v4_link_triggers_unsorted. CATALOG_SCHEMA_VERSION is 4, and a catalog at an earlier version is copied aside and migrated in place, not rebuilt. RELEASED is still empty. The claim that the 'one-coordinated-edit-then-freeze reason ... is gone with the migration chain' is also out of date, because the migration chain is back.
  - quote: `Until the first release every schema change is an edit to `crates/catalog/src/baseline.sql`; a catalog of another layout takes `classify`'s `RebuildCarry`, or is made again (§1.2).`
  - evidence: crates/catalog/src/baseline.sql:3 ('Frozen at version 1: each change after it is a migration'); crates/catalog/src/schema.rs:8-12 and :95-101 (MIGRATIONS with three Sql steps); crates/model/src/versions.rs:62 (CATALOG_SCHEMA_VERSION = 4); crates/catalog/src/classify.rs:12 (RELEASED = &[]); commit 2d4cdcc0 message ('The baseline is frozen at version 1; placeholder_marks is the migration to version 2').
- L874 [contradiction] Since 2d4cdcc0 the baseline is frozen, so new tables, columns, indexes and triggers can no longer go in as in-place edits to baseline.sql. Each one is a new migration.
  - quote: `**2.1 Baseline objects** (edits to `crates/catalog/src/baseline.sql`).`
  - evidence: crates/catalog/src/baseline.sql:3; crates/catalog/src/schema.rs:8-10 ('The baseline is frozen: every change to the layout is a migration'); commit 2d4cdcc0.
- L622 [status-stale] CATALOG_SIZE_PLAN phases 1 and 2 have already landed (Status row Pre-1.1 says Built). `mfolders` and `links_mn` on `path_name_key(name)` are in the baseline, and no `order_key` column is left anywhere. Step 3.6 is now Moot ('import --again': the command line is gone), so the order key cannot replace anything there.
  - quote: ``docs/plans/CATALOG_SIZE_PLAN.md` (the `mfolders` table and the `path_name_key` expression index) lands first (Q-N3, decided 2026-11-25), and its key replaces `order_key` in 3.6, 4.1 and 7.4`
  - evidence: crates/catalog/src/baseline.sql:301 (mfolders), :487 (links_mn ON links(mid, missing, path_name_key(name))); `git grep order_key crates/catalog/src/baseline.sql` returns nothing; plan line 1365 (3.6 does not apply).
- L647 [wrong-behavior] The compile-option test asserts only DEFAULT_MEMSTATUS=0 and DEFAULT_LOOKASIDE=1200,200. Nothing checks TEMP_STORE. vendor/README.md is listed among 1.1's Files, but it still describes the feature as setting only MEMSTATUS and LOOKASIDE, and it still says the fork has 'two local commits'.
  - quote: ``SQLITE_TEMP_STORE=0` beside `SQLITE_DEFAULT_MEMSTATUS=0` and the lookaside in the fork's feature, pinned by the same test.`
  - evidence: crates/catalog/src/core.rs:346-360 (sqlite_is_built_with_the_photo_gallery_defaults asserts MEMSTATUS and LOOKASIDE only); vendor/README.md:95-104; `git grep TEMP_STORE crates` matches only a doc comment in schema.rs:148.
- L641 [status-stale] D21 has not been built, and no Status row tracks it, even though the decision index maps D21 to 1.1 and every 1.1 subrow is Built. Nothing sets SQLite's temp directory. `Owner::Sqlite` is used only in a spill test, and no catalog code opens a ScratchRoot for SQLite. So SQLite's temp files still go to the OS default temp folder.
  - quote: `` **D21. Temp dir.** `<catalog>.scratch/sqlite` (one ScratchRoot name), created first. On Windows it is aliased with `openable_folder` (in the data folder's `sqlite-aliases`, which `Layout` names); on Unix the path bytes go to `sqlite3_temp_directory`. ``
  - evidence: `git grep -n 'temp_directory\|SQLITE_TMPDIR\|Owner::Sqlite' crates` finds only crates/spill/src/owner.rs:30,44 and crates/spill/src/scratch.rs:213 (test); the only production ScratchRoot::open is crates/scan/src/frames.rs:508; plan line 478 ('D21 temp dir → 1.1'); Status rows 1.1.1-1.1.4 are all Built.
- L653 [status-stale] Only the lint exists (tools/boundaries.py:450). I found no 400k-row sort heap-highwater test and no 200k-row trigger-UPDATE journal test in the catalog or dbfile crates. The compile-option test does not cover TEMP_STORE (see the finding at line 647). Also, with SQLITE_DEFAULT_MEMSTATUS=0 SQLite does not track heap highwater, so the heap test as written may not be possible.
  - quote: `- **Tests:** the compile option; a 400k-row sort raises the heap highwater by less than 8 MiB; a 200k-row trigger UPDATE   journals on disk; a lint (`no_memory_temp`) refuses `temp_store = MEMORY`.`
  - evidence: `git grep -n '400_000' crates/catalog/src crates/dbfile` returns nothing; the 200_000 hits are an unrelated keys test (lifecycle.rs:868) and progress tests (dbfile/src/progress.rs:308,343); core.rs:358 asserts DEFAULT_MEMSTATUS=0.
- L658 [wrong-value] The role list leaves out `Role::Crop`. The cache list leaves out three values: the Rebuild role's 64 MiB, the walk's 64 MiB `WALK_CACHE_KIB`, held for its run through `cache_at_least`, and the work-list cursors' 4 MiB. The grid reader no longer raises its cache per job: `Role::Grid` opens at 256 MiB, and reader.rs releases its memory after each job.
  - quote: `Roles: Keeper, Pool, Grid (the 256 MiB reader), Inbox, Lane (one per drive), Coordinator, Pairing, Prepare, Rebuild phases, Upgrade, Removal, RootsReader, ThumbWriter, ThumbReader, Names (`names.sqlite`, 7.16), Watch (the USN watch's read-only reader, 3.9).`
  - evidence: crates/catalog/src/role.rs:24-27 (Crop), :54-79 (GRID_KIB 256 MiB, REBUILD_KIB 64 MiB, WRITE_KIB 16 MiB, ROOTS_KIB 2 MiB); crates/scan/src/pace.rs:16 (WALK_CACHE_KIB = 64 MiB), crates/scan/src/run.rs:173; crates/catalog/src/cursors.rs:95 (CACHE_KIB = 4096); crates/app/src/reader.rs:218 (open_for(..., Role::Grid, ...)), :229-231 (release_memory).
- L658 [other] `SETTINGS` holds neither the busy timeout nor the autocheckpoint. `apply_settings` sets `pg_dbfile::BUSY_TIMEOUT` (5 s) before it runs SETTINGS, and then calls `set_wal_autocheckpoint(conn, 0)`. Not every connection keeps 5 s: the inbox writer lowers its timeout to 100 ms. Line 716 says the same thing ('the connection's `busy_timeout` (`SETTINGS`, 5 s)').
  - quote: `every connection uses `SETTINGS` (8 MiB cache, `temp_store` now `FILE`, `busy_timeout = 5000`, `wal_autocheckpoint = 0`)`
  - evidence: crates/catalog/src/schema.rs:151-161; crates/dbfile/src/lock.rs:14 (BUSY_TIMEOUT = 5 s); crates/app/src/inbox.rs:130,993 (100 ms).
- L660 [renamed-or-moved] `Catalog::open` lives in open.rs and `register` in schema.rs; only `read_only` is in core.rs. The cacheflush, CACHE_WRITE and WAL frame-count FFI live in a separate crate, `pg_sqlite` (crates/sqlite), which batch.rs imports. pg_platform::sqlite holds no FFI of this kind. pg-dbfile does not forbid unsafe code: it uses `deny(unsafe_code)` with module-level `expect`s, and it contains SQLite FFI (sqlite3_db_status, sqlite3_config, and the profile's trace callback). `sqlite3_temp_directory` is not called anywhere.
  - quote: `Connection setup stays in `pg_catalog::core` (`open`, `read_only`, `register`) and the cache's own in `pg_thumbcache`. The parts that need FFI the safe rusqlite API lacks (`sqlite3_db_cacheflush`, the CACHE_WRITE status, `sqlite3_temp_directory`) go in `pg_platform::sqlite`, beside `openable_folder` and `attach_bytes`. `pg-catalog` and `pg-dbfile` forbid unsafe code, so they cannot host them.`
  - evidence: crates/catalog/src/open.rs:84,90; crates/catalog/src/schema.rs:396 (register); crates/catalog/src/core.rs:236 (read_only); crates/sqlite/src/lib.rs:1-3,16,26,41; crates/catalog/src/batch.rs:22 (use pg_sqlite::{cache_writes, flush_cache, wal_frames}); crates/dbfile/src/lib.rs:16-18, cache.rs:6, config.rs:13, profile.rs:125-161; crates/catalog/src/lib.rs:15 (forbid).
- L664 [status-stale] Of these four, only `list_grid` still reads under one long snapshot. `mark_missing` is a paged sweep (3.3, Built). `status()` reads the one counts row, plus one count(*) over present_pdq_pairs. The work lists are keyset cursors that read one page per transaction (4.1, Built).
  - quote: `Today's long snapshots: `mark_missing`'s read, `status`, the work lists and `list_grid`.`
  - evidence: crates/catalog/src/roots.rs:337-360 (mark_missing → sweep_unseen/sweep_ledger, paged); crates/catalog/src/lookup.rs:292-304 (status reads counts::read plus one pdq count); crates/catalog/src/cursors.rs:92 (PAGE_ROWS); crates/catalog/src/browse/read/grid.rs:178 (list_grid); Status rows 3.3, 2.6.2, 4.1.1.
- L666 [renamed-or-moved] The work built for 1.2 landed in files this list does not name: open.rs (Catalog::open), role.rs (Role), crates/dbfile/src/progress.rs (the progress handler and WAL hook), crates/dbfile/src/write_tag.rs (the authorizer and write tags) and crates/sqlite (the FFI). The Status rows 1.2.1-1.2.7 cite these files.
  - quote: `- **Files:** `crates/catalog/src/core.rs`, `crates/catalog/src/types.rs`, `crates/platform/src/sqlite.rs`,   `crates/thumbcache/src/schema.rs`, every `Catalog::open` caller (D19), `crates/app/src/catalogs.rs`.`
  - evidence: crates/catalog/src/open.rs:84; crates/catalog/src/role.rs; crates/dbfile/src/progress.rs:44,121,154; crates/dbfile/src/write_tag.rs:1-9; crates/sqlite/src/lib.rs.
- L671 [wrong-behavior] Under the links model, the tagged column is `links.missing`. An UPDATE of it is allowed only inside a tagged scope. `files.missing` is derived by the `links_file_*` triggers: a write of it from a trigger is allowed, and any other is denied.
  - quote: `the authorizer (an SQLITE_UPDATE on `files.missing` is denied unless the statement's tag is     allowlisted, 3.8)`
  - evidence: crates/dbfile/src/write_tag.rs:1-5.
- L673 [wrong-value] pg_sqlite is not the only crate with SQLite-related unsafe code. pg-dbfile has unsafe blocks for sqlite3_db_status, sqlite3_config and the profile's trace hook, and pg_platform::sqlite has Windows unsafe code. This sentence also contradicts D4 two paragraphs earlier, which puts the FFI in pg_platform::sqlite.
  - quote: `**Span recording** is a VFS shim in `pg_sqlite`, the one crate allowed `unsafe`.`
  - evidence: crates/dbfile/src/cache.rs:6,15; crates/dbfile/src/config.rs:13,30; crates/dbfile/src/profile.rs:125-161; crates/platform/src/sqlite.rs:8,230.
- L690 [status-stale] The thumbnail cache's `pending_for` is gone, so the rebuild's carried source is the only production caller of `attach_uri`. The test oracle (`carry_rows_oracle`) still uses `attach_bytes`.
  - quote: `Today's only callers are the rebuild's carried source and the thumbnail cache's legacy `pending_for`, which 4.6     deletes.`
  - evidence: `git grep -n 'attach_uri\|pending_for' crates` → crates/catalog/src/rebuild.rs:43,1423 (production) and :2395 (test); no `pending_for` in crates; rebuild.rs:2192 (oracle's attach_bytes).
- L716 [status-stale] The FIFO ticket gate is built (Status 1.4.1, 1.4.2), including the 1 s / 2 ms yield. `Patience` now only covers the wait for SQLite's write lock after the gate, against other processes or connections the gate cannot see.
  - quote: `Today's `Patience` loop retries BEGIN IMMEDIATE every 50 ms, which is not FIFO.`
  - evidence: crates/catalog/src/transaction.rs:19-23 (catalog.tx.gate vs catalog.tx.busy with Patience retries), :41 (RETRY_EVERY 50 ms), :92-97 (YIELD_AFTER 1 s, YIELD_FOR 2 ms).
- L744 [other] Both Vec builders still exist, and one production path still uses them. `discard_removal` calls `folder_ids_under`, which wraps `types::folders_under`. The Status table marks 1.5 Built with no caveat.
  - quote: `It replaces the     `Vec` of folder ids (`folders_under`, `folder_ids_under`).`
  - evidence: crates/catalog/src/types.rs:91 (folders_under); crates/catalog/src/removal.rs:412 (discard_removal → folder_ids_under), :653-655.
- L766 [wrong-value] The codec gained an aux value (8 bytes when present) and the caller's extra field (row 1.6.11, built 2026-12-08). Its worst frame is now 43 + 2·units bytes, and a test asserts that bound. This bullet also mentions only flag bits and 'one extra varint field', not the aux value.
  - quote: `Worst case     27 + 2·units B;`
  - evidence: crates/spill/src/codec.rs:1-17 ('The fixed parts are at most 43 bytes ... a worst frame is 43 + 2·units bytes'), :468-483 (a_worst_frame_is_within_its_bound_and_fits_a_block); Status row 1.6.11.
- L811 [broken-link] docs/plans/ADAPTIVE_READERS_PLAN.md was deleted on 2026-11-28 ('Close the adaptive readers plan: delete it, keep its results').
  - quote: `ConcurrentReader (the pipeline's readers are tuned per   drive, `docs/plans/ADAPTIVE_READERS_PLAN.md`)`
  - evidence: `git log --diff-filter=D -- docs/plans/ADAPTIVE_READERS_PLAN.md` → 89bd8f23 (2026-11-28); the file is not in `git ls-files`.
- L834 [renamed-or-moved] This was built as separate functions, `run_feed` and `batched_feed`, which end with `Ended`. `run` and `batched` keep the slice form and their old return types (`Result<(), Failed>`, `(W, Result<(), Halt<E>>)`). So 'run(...) -> Ended' (line 836) describes the feed functions, not `run`.
  - quote: `**A feed instead of a slice.** `run` and `batched` take a `Feed` that yields items in pages (a keyset cursor, 4.1),     beside today's slice form for small lists.`
  - evidence: crates/jobs/src/pipeline.rs:1200-1206 (run → Result<(), Failed>), :1248 (run_feed), :1116-1124 (Ended), :2251-2259 (batched → (W, `Result<(), Halt<E>>`)); Status 1.8.1.
- L844 [status-stale] `lower_total` and `raise_total` exist (Status 1.8.1 Built). What `Control` still lacks is `set_total`.
  - quote: `Control gains `lower_total` and `raise_total` (today only `begin`, `add` and `set_done`).`
  - evidence: crates/jobs/src/control.rs:639 (begin), :657 (add), :666 (set_done), :672 (lower_total), :678 (raise_total).
- L876 [status-stale] `analysis_removed` now also clears `files.borders_due` (D7's borders part is built). `seq` is stamped by `files_pending_stamp` when pending goes from 0, so only a row whose pending was already non-zero gets no seq stamp.
  - quote: `Today `analysis_removed` sets `pending = 1`, and `analysis_removed_stamp` stamps `changed` (`crates/catalog/src/baseline.sql`).`
  - evidence: crates/catalog/src/baseline.sql:566-569 ('The file's borders go with its analysis (D7)': UPDATE files SET pending = 1, borders_due = 0), :623-626 (analysis_removed_stamp), :848-855 and :1273-1280 (files_pending_stamp).
- L878 [wrong-behavior] `files_source_changed` (and `files_pending_changed`) also fire on `content_gen`. `files_pending_stamp` is built, not new. `counts.bulk` suppresses two stamps, not only that one: it also suppresses `files_borders_stamp`, for the borders' Pass A.
  - quote: `Today `files_pending_changed` recomputes it, and `files_source_changed` stamps `seq` and `changed` on size, mtime, turns or missing changes. A new trigger, `files_pending_stamp` (AFTER UPDATE OF pending, WHEN old = 0 AND new ≠ 0), stamps `changed` and `seq`. Upgrade Pass A suppresses only that stamp, through an in-transaction `counts.bulk` flag.`
  - evidence: crates/catalog/src/baseline.sql:814-822 (files_pending_changed incl. content_gen), :838-845 (files_source_changed incl. content_gen), :1267-1288 (both stamps recreated with the bulk condition).
- L880 [status-stale] `files UNIQUE(volume, file_ref)` and `folders.path_key` are already named indexes (`files_identity`, `folders_path_key`). After the links model, `roots`, `root_removals` and `folder_failures` have inline `folder_id UNIQUE`, not path columns. New inline uniques include `folders UNIQUE(id, mid)`, `UNIQUE(parent_id, name_key)`, `directories UNIQUE(volume, file_ref)` and `volumes.serial UNIQUE`.
  - quote: `Today's inline constraints: `files UNIQUE(volume, file_ref)`, `folders.path_key`, `roots.path`, `root_removals.path`, `file_failures(file_id, pass)`, `notices.key`, `folder_failures.path_key`, `file_writes PK(file_id, kind)`.`
  - evidence: crates/catalog/src/baseline.sql:441 (files_identity), :444 (folders_path_key), :241 (root_removals folder_id UNIQUE), :252 (roots folder_id UNIQUE), :201 (folder_failures folder_id UNIQUE), :325-326 (folders UNIQUE(id, mid), UNIQUE(parent_id, name_key)), :340 (directories), :293 (volumes.serial UNIQUE), :155 (file_failures), :128 (notices.key), :192 (file_writes PK).
- L882 [missing-symbol] `files` no longer has an `order_key` column. Names and their order key live on `links`, through `links_mn (mid, missing, path_name_key(name))`.
  - quote: ``files.order_key` is still drive-free, so a reader that ranges over it to mean "under a root" adds the `under_root!` folder test.`
  - evidence: crates/catalog/src/baseline.sql:356-380 (files columns, no order_key), :487 (links_mn); `git grep order_key crates/catalog/src/baseline.sql` returns nothing.
- L891 [missing-symbol] Neither `files_present` nor `files_order` exists any more. `files` has no `folder_id` or `order_key` column, and `files_present_order` itself is built.
  - quote: `Today's `files_present` is keyed by     `folder_id`, and `files_order` by `order_key`, so neither serves the (volume, place) walk.`
  - evidence: crates/catalog/src/baseline.sql:506 (files_present_order); `git grep -n 'files_present\b\|files_order\b' crates/catalog/src` returns nothing.
- L894 [wrong-value] The line has moved. The index is at baseline.sql:514, and the read of it is pair.rs:522-526 (the doc comment on it is at :519).
  - quote: `As built, the index is on `files(id)` instead (`files_unpaired ON files(id) WHERE unpaired = 1`, `baseline.sql:513`, read by     `pair.rs:521`).`
  - evidence: crates/catalog/src/baseline.sql:514; crates/catalog/src/pair.rs:519-526.
- L904 [renamed-or-moved] There is no `files_mn`. The expression index is `links_mn ON links(mid, missing, path_name_key(name))`, and the one-transaction REINDEX the text describes is `REINDEX links_mn` (upgrade.rs:571). Names are on `links`, so a stored name key would be a links column, not a files column.
  - quote: `replaces the expression in     `files_mn` (`path_name_key(name)`), which becomes an index on the column.`
  - evidence: crates/catalog/src/baseline.sql:487; crates/catalog/src/upgrade.rs:571; crates/catalog/src/lifecycle.rs:329; Status row 2.1.25.
- L909 [wrong-value] These line numbers are off: `CREATE TABLE links` is at :391, `links_mn` at :487 and `links_fm` at :490. The baseline shifted after the record commit (00e13c0d, 2d4cdcc0), and :485 and :488 were already off by one at 4f6db808.
  - quote: `the `links` table is in place (`baseline.sql:390`, with `links_mn`, `links_fm`,   `links_name` and `links_file`). Missing: `links_present(folder_id) WHERE` the file is present, for the tree and the   removal's pages (the present-link index is `links_fm`, `baseline.sql:488`); and `links_order`, the grid's name order   (`links_mn`, `baseline.sql:485`, serves it).`
  - evidence: crates/catalog/src/baseline.sql:391, :487, :490; `git show 4f6db808:crates/catalog/src/baseline.sql` has links at 390, links_mn at 486, links_fm at 489.
- L913 [wrong-value] These line numbers have moved. The triggers are at :858-871, `present` at :324 and `folders_path_key` at :444. On the following lines, `volume` is at :319 (not :317), `parent_id` at :316 (not :314), `path` at :320 (not :318), and `directories` at :336-341 (not :334-339).
  - quote: `maintained by the `folders_present_*` triggers, `baseline.sql:856-869`)   is in place (`baseline.sql:322`). `folders_shown` does not exist (no column). The path key UNIQUE is the named   index `folders_path_key` (`baseline.sql:442`).`
  - evidence: crates/catalog/src/baseline.sql:316, 319, 320, 324, 336-341, 444, 858-871.
- L922 [wrong-value] As built, `write_parked_roots` is keyed by folder: `folder_id INTEGER NOT NULL UNIQUE REFERENCES folders(id)`. It has no `path` column. Status row 2.1.3 already says 'keyed by `folder_id`'.
  - quote: ``write_parked_roots(root_id PK, path UNIQUE, recheck_at, state)``
  - evidence: crates/catalog/src/baseline.sql:259-264.
- L951 [renamed-or-moved] None of the four grid trigger names exists. The grid's log and stamps are `links_removed_log` and `links_listing_changed`, which write the removed and renamed rows to `files_log`, plus `analysis_cut_stamp`, `analysis_listing_changed` and `files_listing_changed`. There are 14 counts triggers (counts_files_*, counts_analysis_*, counts_writes_*, counts_retry_*), not about 12. Status 2.1.6 and 2.6.1 already say 14.
  - quote: `- **Triggers:** grid (`files_removed`, `files_renamed`, `analysis_cut_changed`, `analysis_shape_changed`); D8's   `files_pending_stamp`; `folders.present`; `pdq_indexed_removed`; dups (`hash_runs` and `pdq_near` upkeep, band   counters); counters (about 12, each gated by its family cursor)`
  - evidence: crates/catalog/src/baseline.sql:726, 736, 744, 753-763, 765-769; :1039-1176 (14 counts_* triggers).
- L961 [status-stale] The catalog model has landed, and `files` has no `folder_id` or `name` (both are on `links`). Today three triggers unpark a file's writes: `files_unpark_writes` on files.missing, `links_unpark_writes` on links.folder_id, and `links_unpark_writes_new` on a link INSERT. Migration v4 makes each run only when a parked write exists. None of them resets `attempts`.
  - quote: ``file_ref`, `size`, `mtime` (and its links once the catalog model, §1.2, lands). It sets `parked_folder = NULL, attempts = 0`. Today it   fires on `folder_id` and `missing` only and leaves `attempts``
  - evidence: crates/catalog/src/baseline.sql:1250-1266; crates/catalog/src/migrations/v4_link_triggers_unsorted.sql header ('Each now runs only when the file has a parked write').
- L965 [status-stale] `pairs_owed`, `placeholders`, `folder_failures`, `ledger_ack`, `file_ratings` and `border_marks` are already in CARRIED. `thumb_forget` and `bulk_walks` do not exist yet. Newer tables already have classes: `placeholder_marks` (v2) is NOT_CARRIED, `deferred_ddl` (v3) is TRANSIENT, and `verdicts`, `fixes`, `directories`, `mfolders`, `links` and `volumes` are CARRIED.
  - quote: `Tables added since 2026-11-07   that need a class: `pairs_owed`, `placeholders`, `folder_failures`, `ledger_ack`, `file_ratings`, `border_marks`,   `thumb_forget`, `bulk_walks` (and `scan_leases`, which is TRANSIENT).`
  - evidence: crates/catalog/src/rebuild.rs:956-1007 (CARRIED), :1012 (TRANSIENT = scan_leases, deferred_ddl), :1019 (NOT_CARRIED = hash_runs, counts, placeholder_marks).
- L977 [missing-symbol] `make_replacement`, `carry_rows` and `copy_tables` no longer exist. The state machine has replaced them. The oracle is `carry_rows_oracle` and `copy_tables_oracle`, in the `cfg(test)` module `oracle`. rebuild.rs also has the submodules `folders` and `locate`.
  - quote: ``crates/catalog/src/rebuild.rs` (today `make_replacement`, `carry_rows`, `copy_tables`, `CARRIED`,   `TRANSIENT`; the old `copy_tables` is kept under `cfg(test)` as the oracle)`
  - evidence: `git grep -n 'make_replacement\|fn carry_rows\|fn copy_tables' crates` → only crates/catalog/src/rebuild.rs:2186 (carry_rows_oracle) and :2200 (copy_tables_oracle) under #[cfg(test)] mod oracle (:2178).
- L1085 [status-stale] The Status table marks 2.4 Built, but `pdq_indexed` does not exist, so no hash store can assign its seq. That part waits on §5.0 (Status 2.1.22).
  - quote: `A hash store assigns the     `pdq_indexed` seq when quality is at least `MIN_QUALITY` and a dihedral exists.`
  - evidence: `git grep pdq_indexed crates` returns nothing; Status rows 2.4 (Built) and 2.1.22 (Not built).
- L1118 [renamed-or-moved] `recompute_keys_all` (now upgrade.rs:709) and `lifecycle::recompute_keys` are `#[cfg(test)]`, kept only for the rebuild's oracle (2d4cdcc0). The Upgrade's Keys step is `upgrade::keys`, which runs paged phases 0-2 (placeholders, finals, mfolder sweep) and then `REINDEX links_mn`.
  - quote: ``recompute_keys_all` (`upgrade.rs:708`)     pages by id, and each folder's keys come from its own stored path, not its parent's, so paging by id is sound;`
  - evidence: crates/catalog/src/upgrade.rs:554-574 (fn keys, phases, REINDEX links_mn), :704-709 (#[cfg(test)] recompute_keys_all); crates/catalog/src/lifecycle.rs:231-236 (#[cfg(test)] recompute_keys); commit 2d4cdcc0 ('lifecycle::recompute_keys and upgrade::recompute_keys_all are now only the oracle's').
- L1150 [other] `status()` reads the counts row and one more `count(*)`, over `present_pdq_pairs`, because the band counters do not exist yet (Status 2.6.7).
  - quote: ``status()` reads one row instead of 8 `count(*)`.`
  - evidence: crates/catalog/src/lookup.rs:292-304.
- L1154 [wrong-behavior] The tree does not read `folders.present`, and nothing does. `FOLDER_COUNTS` groups present links from the `links_fm` index. Status row 7.11 records the same. This bullet also cites `baseline.sql:856-869` for the triggers, which are now at :858-871.
  - quote: `The folder tree reads `folders.present` (559,138 rows) instead of grouping the whole     files index (`FOLDER_COUNTS`, 53.6 s cold).`
  - evidence: crates/catalog/src/browse/read/tree.rs:8-13 (FOLDER_COUNTS: SELECT folder_id, count(*) FROM links WHERE missing = 0 GROUP BY folder_id); `git grep 'folders.present\|present FROM folders' crates/catalog/src/browse` returns nothing; crates/catalog/src/baseline.sql:858-871.
- L1157 [wrong-behavior] The import cursor's total is `counts.pending` alone. `failed_retryable` is not added. The totals are read in cursors.rs, not work.rs (which the 2.6 Files list names).
  - quote: `Totals: borders total = `counts.borders_due`; import total = `counts.pending + counts.failed_retryable`, read with S0     in the cursor's first transaction.`
  - evidence: crates/catalog/src/cursors.rs:942 (counts::read), :955-958 (Shape::Import → totals.pending; Shape::Borders → totals.borders_due).
- L1164 [status-stale] Since 2d4cdcc0, a catalog at an older schema version is copied aside and migrated in place. `PreparePhase` has `Backup`, `Migrate`, `Checkpoint`, `Fsync` and `Vacuum`. A migration costs at least a copy of the file, so the preparation is not O(1) for a migration or a vacuum either.
  - quote: ``prepare` is O(1) except for a rebuild.`
  - evidence: crates/model/src/progress.rs:34-68 (PreparePhase: Backup, Migrate{from,to,step,steps}, Vacuum); crates/catalog/src/schema.rs:9-10 ('`Catalog::prepare`'s Upgrade: a copy aside, then the migrations').
- L1166 [renamed-or-moved] `crates/desktop/src/app.rs` and `crates/desktop/cpp/gpu_device.cpp` do not exist. 1aa9ab10 (2026-12-05) split the desktop app into area crates. The open is `pg_desktop_core::app::open` (crates/desktop-core/src/app.rs), and the GPU device and `show_windows` are in crates/desktop-media/cpp/gpu_device.cpp.
  - quote: `- **Files:** `crates/desktop/src/{app.rs, lib.rs, preparing.rs (new)}`, `crates/desktop/qml/Preparing.qml` (new),   `crates/desktop/cpp/gpu_device.cpp`,`
  - evidence: `git log --diff-filter=DR -- crates/desktop/src/app.rs crates/desktop/cpp/gpu_device.cpp` → 1aa9ab10; crates/desktop-core/src/app.rs:27; crates/desktop-media/cpp/gpu_device.cpp:141 (show_windows); crates/desktop/src/lib.rs:221.

**Owner decisions:**

- {"line":1064,"question":"With the baseline frozen at version 1 and migrations v2 to v4 already shipping before any release, is 2.3's post-freeze machinery still triggered only by 'the first release makes RELEASED non-empty'? Do the guard test that refuses CREATE INDEX on LARGE_TABLES in migrations, and the large-table Step kinds, become due now?","context":"2d4cdcc0 froze the baseline because an in-place edit made every existing catalog rebuild (18 hours on the real catalog). D1 (line 1067) and §1.2 still say the schema is edited in place until the first release. Since then, three migrations have been added before any release, and RELEASED is still empty (classify.rs:12)."}
- {"line":904,"question":"Where does the stored name key live: a `name_key` column on `links`, indexed in place of `links_mn`'s `path_name_key(name)` expression, or on `files` as the plan says?","context":"Names are on `links` under the links model, and the expression index is `links_mn` (baseline.sql:487). The plan text still says `files.name_key` replacing `files_mn`. Status row 2.1.25 already asks this. The answer decides 2.5's Key step (line 1121) and `REINDEX links_mn` (upgrade.rs:571)."}
- {"line":641,"quote":"","question":"Is D21 (SQLite temp under `<catalog>.scratch/sqlite`, through ScratchRoot with the Sqlite owner) still wanted, or does `temp_store = FILE` in the OS temp folder settle 1.1?","context":"No code sets a temp directory. `Owner::Sqlite` is used only in a spill test. All 1.1 Status rows are Built, with no row for D21. Without D21, the scratch ledger's disk reservations do not cover SQLite's temp files."}
- {"line":1157,"question":"Should the import total add `counts.failed_retryable`, as the plan says, or are retryable failures already counted by `counts.pending`, so the plan text should drop the term?","context":"cursors.rs:956 uses `totals.pending` only. Status 2.6.5 says `failed_retryable` is 0 today because no retries exist."}

## CONSISTENCY_PROGRAM_PLAN.md 1-56

agent acc468c8ed9d35157

**Summary:** The doc is substantially stale. Most of its code citations have moved since its 9d167729 record header: the desktop crate split, the CLI's removal, the move of eval to uv, and the codebase-review fixes. Several open items have landed or become moot: P-004's pin move, TL-007's push, DOC-072's figures, the Phase 5 comment, the ExifTool timeout and respawn tests, and a later cargo-deny pass. The open items that remain still need most of their line numbers and paths corrected.

- L3 [stale-commit-or-date] The header says the content holds as of 9d167729. Since then 414 commits have landed. Most of the doc's code citations have moved or are gone: the desktop crate split, the CLI's removal, the move of eval to uv, and the codebase-review fixes. The header no longer vouches for what the body says.
  - quote: `> Record: content as of commit `9d167729`, 2026-11-23.`
  - evidence: git log --oneline 9d167729..HEAD | wc -l -> 414. The only later commit touching this doc, e8b2db6e (2026-11-28), added this header line and nothing else. See the line-specific findings below (1aa9ab10, dce78ba0, 8561ca80, 94c4dec0, 3ee33730).
- L13 [wrong-behavior] lint.py does more than cargo metadata on fuzz/: it also runs cargo fmt --check and cargo clippy -D warnings on the fuzz workspace. Only the eval/*-decoders workspaces get just the metadata check, and CI separately type-checks eval/jpeg-decoders.
  - quote: `It does not cover `fuzz/` or `eval/*-decoders` (separate workspaces); `tools/lint.py` runs `cargo metadata --locked` on them.`
  - evidence: tools/lint.py:47-52: cargo metadata on fuzz, then `cargo fmt --manifest-path fuzz/Cargo.toml --check` and `cargo clippy --manifest-path fuzz/Cargo.toml ... -D warnings`, then metadata on eval/jpeg-decoders and eval/png-decoders. .github/workflows/ci.yml:379 runs `cargo check --manifest-path eval/jpeg-decoders/Cargo.toml --locked`.
- L14 [wrong-behavior] The wasm step is a `cargo check --target wasm32-unknown-unknown`, not a clippy variant. The list also leaves out steps lint.py and the recipe now run: clippy with the specta, fault (pg-app, pg-driver), instrumented (pg-dbfile, pg-catalog) and qt-thread-test features; fuzz fmt and clippy; `uv lock --check`; `npm ci --dry-run` for markdownlint; and the `_lint-tools` version check the recipe runs first.
  - quote: ``tools/lint.py` (fmt, clippy `-D warnings` including the wasm and `dhat-heap` variants, `boundaries.py`, cargo-machete, ruff, markdownlint, and `cargo doc` with `-D warnings`), then the separate `lint-qml` recipe.`
  - evidence: tools/lint.py:20-61 (wasm at :45 is `cargo check`; feature clippys at :23-44; uv/npm at :55-56); Justfile:172 `lint: _qt _lint-tools && lint-qml`; Justfile:166-167 `_lint-tools` runs tools/check_lint_tools.py.
- L15 [wrong-value] The repo's test recipe is now `just test`, which runs `cargo test --workspace --locked --features pg-driver/fault`; a plain `cargo test --workspace` leaves out the fault-injection tests. Two more test recipes exist that CI runs and G-full leaves out: `just test-qt` and `just test-eval`.
  - quote: `then `cargo test --workspace` and `just test-tools``
  - evidence: Justfile:86-87 `test *args: _qt` -> `cargo test --workspace --locked --features pg-driver/fault`; Justfile:92-93 `test-qt` ("CI runs it in the Windows job"); Justfile:96-97 `test-eval` ("CI runs it in the Windows job"); docker/check.py:3-4 lists `just test`, `just qmltest`, `just test-tools`, `just test-eval` as CI's steps.
- L22 [wrong-value] Two of the three line numbers have drifted; picker.rs:22 is still right.
  - quote: ``crates/platform/src/dirs.rs:48` (`is_absolute_for`), `crates/platform/src/native.rs:216` (`form_of`) and `crates/platform/src/picker.rs:22` (`has_drive_or_share`)`
  - evidence: crates/platform/src/dirs.rs:64 `fn is_absolute_for(windows: bool, path: &str) -> bool`; crates/platform/src/native.rs:304 `fn form_of(path: &[Unit]) -> Form`; crates/platform/src/picker.rs:22 `fn has_drive_or_share`.
- L22 [wrong-value] The shell_form work package has moved in MOUNT_POINTS_PLAN.md. Lines 90-97 now hold the end of work package 4 and the CLI work package 5. The shell step is work package 6, at lines 99-109.
  - quote: `the planned `shell_form` (`docs/plans/MOUNT_POINTS_PLAN.md:90–97`)`
  - evidence: docs/plans/MOUNT_POINTS_PLAN.md:99 `### 6. The dialog's start folder (`platform/src/picker.rs`, `picker/shell.rs`)`; :101 `Replace shell_path and has_drive_or_share with one fallible shell_form(...)`; :92 is `### 5. CLI exit status and wording`.
- L23 [wrong-value] rebuild.rs has been reworked (resumable copy, manifest), and lines 78-83 are no longer the failed-carry code. A failed carry is now `Carry::Nothing(reason)`: it is set when the path rules differ or the old file holds no catalog, and by `restart_without_rows` on a data error or after a corruption retry. It is reported as `Carried::Nothing { reason }`. The behaviour itself, a rebuild without the rows, is unchanged.
  - quote: `reported as `Carried::Nothing` (`crates/catalog/src/rebuild.rs:78-83`)`
  - evidence: crates/catalog/src/rebuild.rs:28-31 (module doc: data errors carry no rows; corruption retried once, then not carried); :1206-1212 (`Carry::Nothing` on a rules mismatch or no catalog); :1959-1962 `restart_without_rows`; :1933-1934 map to `Carried::Nothing { reason }`.
- L25 [renamed-or-moved] The desktop app was split into area crates, so these QML files moved. YandexPanel no longer concatenates " (" + count + ")": the group title is the Fluent message `ui-group-count = { $text } ({ $other })`. StatusBar's mark is now the emoji form ⚠️ (VS16). All the cited line numbers have changed.
  - quote: ``crates/desktop/qml/YandexPanel.qml:79` uses `" (" + count + ")"`; the HUD, FilterBar and SaveViewDialog use `" · "`. Glyphs remain at `TopBar.qml:91` (▴/▾), `StatusBar.qml:100` (⚠) and `ResultTile.qml:92` (×).`
  - evidence: git ls-files: crates/desktop-search/qml/YandexPanel.qml, crates/desktop-search/qml/ResultTile.qml, crates/desktop-shared/qml/TopBar.qml, crates/desktop-shared/qml/StatusBar.qml (moved by 1aa9ab10, 2026-12-05). YandexPanel.qml:86 `words.phrase("ui-group-count", ...)`; crates/wording/locales/en/ui.ftl:219 `ui-group-count = { $text } ({ $other })`; TopBar.qml:118 ▴/▾; StatusBar.qml:106 `"⚠️"`; ResultTile.qml:174 `"×"`; Hud is crates/desktop-gallery/qml/Hud.qml, FilterBar crates/desktop-search/qml/FilterBar.qml, SaveViewDialog crates/desktop-shared/qml/SaveViewDialog.qml.
- L33 [wrong-value] Several of the E-017 line citations have drifted. The behaviours still hold. bench_decode.py:141 is now an argparse line; the untried read is at :150-151. In verify.py the error decision is at :599-600, and :578-583 is the per-pair catch at submit. nvimgcodec_bench.py catches Exception at :70, :86, :98. nvjpeg.py catches RuntimeError at :220, :231, :245, :250. run.py's catch spans :341-346 rather than 343-350. accel.py and pdq.py are still right.
  - quote: ``eval/bench_decode.py:141` has no try around each read; `eval/pdq.py:46–53` returns None on any Exception; `eval/verify.py:579–580` records the pair as an error decision; `eval/jpeg-decoders/nvimgcodec_bench.py:98, 114, 126` catch Exception; `eval/jpeg-decoders/nvjpeg.py:285, 299, 304` catch RuntimeError`
  - evidence: eval/bench_decode.py:141 `parser.add_argument("--batch", ...)`, :150-151 `for rel in files: data = (DATA_ROOT / rel).read_bytes()`; eval/verify.py:599-600 `except Exception ... out, diag = {"decision": "error", ...}`; grep 'except' nvimgcodec_bench.py -> 70, 86, 98; nvjpeg.py -> 118 (BaseException, re-raised), 220, 231, 245, 250 (RuntimeError); eval/ann/run.py:341-346.
- L34 [missing-path] eval/jpeg-decoders/requirements.txt no longer exists: the eval environments moved to uv. The wheel is now pinned in the root pyproject.toml's jpeg-decoders group and locked in uv.lock. The ctypes declarations moved to nvjpeg_dll.py, which says it carries nvjpeg.h 13.2 declarations. nvjpeg.py's docstring note is now at lines 5-6.
  - quote: ``eval/jpeg-decoders/nvjpeg.py:6–7` says the declarations come from torchvision's DLL (header 13.2), not the `nvidia-nvjpeg==13.3.2.43` wheel pinned in `eval/jpeg-decoders/requirements.txt:8`.`
  - evidence: git log --diff-filter=DR -- eval/jpeg-decoders/requirements.txt -> 8561ca80 (2026-11-27, "Python: every environment under uv"); pyproject.toml:88 `"nvidia-nvjpeg==13.3.2.43",`; uv.lock:761-762; eval/jpeg-decoders/nvjpeg_dll.py:7 "Declarations are from nvjpeg.h 13.2."; eval/jpeg-decoders/nvjpeg.py:5-6.
- L35 [status-stale] The move has landed. sources.py now reads the parajpeg pin from the root Cargo.toml (the darktorres fork's rev), and linux_build.py and win_build.py clone that pin. Only the re-measurement is still owed: JPEG_DECODERS.md:491 still reports the figures as measured at f45081d. The production pin citations have also drifted: the rev is at Cargo.toml:43, not :40, and in fuzz/Cargo.lock at :370-372, not :353.
  - quote: `The eval harness pins anniigr/parajpeg at `f45081d` (`eval/jpeg-decoders/sources.py:19`), and `linux_build.py` and `win_build.py` use that pin. `docs/reference/JPEG_DECODERS.md:489` also says `f45081d`. *Needs:* move the eval harness to the fork's rev, through the win_build chain, then re-measure.`
  - evidence: eval/jpeg-decoders/sources.py:33 `"parajpeg": workspace_git_pin("parajpeg"),` with the note at :25-27 (landed in 3ee33730, 2026-11-28: git log -S'workspace_git_pin("parajpeg")'); eval/jpeg-decoders/linux_build.py:145 `clone("parajpeg", *sources.PINS["parajpeg"])`; Cargo.toml:43 `parajpeg = { git = "https://github.com/darktorres/parajpeg", rev = "8e2c53a8..." }`; fuzz/Cargo.lock:370-372; docs/reference/JPEG_DECODERS.md:491.
- L39 [status-stale] A newer reference set, 10afeaf19e, was recorded from the committed tree on 2026-11-30, after Phase 10 (ec85b503). `just shots` compares against the newest reference in history. compare_shots.py also refuses a reference whose fixture hashes differ from the tree's, so f4bbb48419 (recorded 2026-11-21) may be refused today.
  - quote: `**QML shots after Phase 10.** *Needs:* run them against the reference set `tools/shots/reference/f4bbb48419`.`
  - evidence: git log -- tools/shots/reference/10afeaf19e -> 85282063 2026-11-30 "Shot reference for 10afeaf19e ... recorded from the committed tree"; tools/compare_shots.py:7 "working tree against the newest reference in its history", :22-23 "A comparison refuses a reference whose hash for a scenario's template ... differs".
- L40 [status-stale] cargo-deny has passed since, with the database: in the Linux check recorded in 07cdf443 on 2026-12-08. That is newer than the ec85b503 pass this entry cites.
  - quote: `**`just deny`.** It passed at `ec85b503`; it needs the advisory database at run time. *Needs:* run it with the database available.`
  - evidence: git show -s 07cdf443 (2026-12-08, "Log: services run in resident spans; the Linux check's deny and cycles pass"): "On Linux, lint, cargo-deny and both module scans pass".
- L38 [other] The entry names no file, so it cannot be checked without guessing. The only C++ environment parser in the tree is `env_flag` in the media crate's gpu_device.cpp, which moved in the desktop split.
  - quote: `**C++ env parser.** It is only spelling-tested. *Needs:* a real test run.`
  - evidence: crates/desktop-media/cpp/gpu_device.cpp:42-49 `bool env_flag(const char* name, bool fallback)` (the comment says it reads values as pg_platform::flag does); at 9d167729 it was crates/desktop/cpp/gpu_device.cpp:44.
- L44 [status-stale] ec85b503 has been pushed: it is an ancestor of origin/main, which is now 703cc034, not c92a28ca. The eval/jpeg-decoders cargo check step has moved to ci.yml:379.
  - quote: ``ec85b503` is on local `main` and is not pushed; `origin/main` is `c92a28ca`. *Needs:* push, then check that the CI step at `.github/workflows/ci.yml:347``
  - evidence: git merge-base --is-ancestor ec85b503 origin/main -> true; git rev-parse origin/main -> 703cc034133ae3ee018af6fff27074fc98e1a7e6; .github/workflows/ci.yml:379 `run: cargo check --manifest-path eval/jpeg-decoders/Cargo.toml --locked`.
- L45 [wrong-value] Every line citation here has drifted. The entry also misses two more unversioned lists that now exist: docker/apt-packages-bench.txt and docker/apt-packages-eval.txt.
  - quote: ``docker/apt-packages.txt` lists unversioned packages, as does `tools/profiling/ci_setup.py:45` (`mold`) and `crates/video/build.rs:49` (`APT_PACKAGES`). `tools/profiling/bench.py:81–82` says the list is not pinned to a snapshot. The Dockerfile base is pinned by digest (`docker/Dockerfile:7`).`
  - evidence: tools/profiling/ci_setup.py:49 `packages.append("mold")`; crates/video/build.rs:71 `const APT_PACKAGES: &str = ...`; tools/profiling/bench.py:97-98 "(docker/apt-packages.txt is not pinned to a snapshot; see docker/Dockerfile)"; docker/Dockerfile:13 `FROM ubuntu:26.04@sha256:d66b...`; git ls-files docker -> apt-packages-bench.txt, apt-packages-eval.txt.
- L46 [wrong-value] The User-Agent string has moved to line 20. It still says Chrome/108.0.0.0.
  - quote: ``crates/yandex/src/http.rs:14` sends `Chrome/108.0.0.0`.`
  - evidence: crates/yandex/src/http.rs:20 `"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/108.0.0.0 Safari/537.36";`
- L50 [status-stale] Both figures have been removed from the code, so neither needs a source. The analysis-order doc now just says "in on-disk order (volume, then MFT record number)" with no speedup. The pairs_again doc no longer gives "0.8 s". No figure is left in this entry.
  - quote: `Two timings have no source: the HDD order speedup (about 3×) at `crates/catalog/src/work.rs:445`, and the 0.8 s pairs pass at `crates/catalog/src/work.rs:558`. ... *Needs:* a source (run date, machine, bench) for each remaining figure.`
  - evidence: git log -S'reads ~3× faster than path order' -> 94c4dec0 (2026-11-26) removed it; crates/catalog/src/work.rs:801 "in on-disk order (volume, then MFT record number)"; work.rs:860-863 pairs_again doc ends "...which stalls the first of them on a library of this size." (no 0.8 s); git grep '3×' crates -> none in catalog.
- L51 [renamed-or-moved] The two duplicate blocking_sync functions were merged into timing.py, so gpu.py and nvimgcodec_bench.py no longer carry the message. nvjpeg.py's error helper moved to nvjpeg_dll.py. The mismatch is still there, between timing.py and nvjpeg_dll.py.
  - quote: `` `eval/jpeg-decoders/gpu.py:45` and `nvimgcodec_bench.py:44` use `cuInit: CUDA error (code N)`; `eval/jpeg-decoders/nvjpeg.py:110` uses `<what>: returned an error (code N)`. ``
  - evidence: 94c4dec0 (2026-11-26) removed blocking_sync from gpu.py and nvimgcodec_bench.py (`from timing import ... blocking_sync`); eval/jpeg-decoders/timing.py:28 `raise RuntimeError(f"cuInit: CUDA error (code {rc})")` (also :30, :38); eval/jpeg-decoders/nvjpeg_dll.py:65 `raise RuntimeError(f"{what}: returned an error (code {status})")`.
- L52 [wrong-value] showAsked is still in Main.qml, but at different lines.
  - quote: `Still in `crates/desktop/qml/Main.qml` (lines 141, 351, 859).`
  - evidence: git grep -n showAsked crates -> crates/desktop/qml/Main.qml:166 `onRevealShown: win.showAsked()`, :398 `function showAsked() {`, :995 `win.showAsked();`.
- L53 [missing-path] crates/cli has been removed (the headless driver replaced the CLI), so the comment is gone with it. Nothing in crates/driver mentions a leaked cache.
  - quote: `**Phase 5, stale comment.** `crates/cli/src/report.rs:23-25` says the thumbnail cache is leaked; nothing in `crates/cli` leaks it now. *Needs:* fix the comment.`
  - evidence: git log --diff-filter=DR -- crates/cli/src/report.rs -> dce78ba0 (2026-11-25, "Headless driver replaces the CLI"); git ls-files crates/cli -> empty; git grep -i leak -- crates/driver -> no matches.
- L54 [wrong-value] The mention has moved to line 14. It is still true that no `missing_tool` function exists; the only other hit is an unrelated test name in tools/test_pgtools.py.
  - quote: `**`docker/check.py:9`.** Names `missing_tool`, which exists nowhere in the code.`
  - evidence: docker/check.py:14 "`<tool> not found: skipped` (missing_tool)"; git grep missing_tool -> docker/check.py:14 and tools/test_pgtools.py:313 (`test_a_missing_tool_ends_the_program`) only.
- L55 [wrong-behavior] crates/exiftool/src/lib.rs has tests named for a timeout and for respawn: a dead ExifTool, and one that exited while idle, are replaced. The first two predate this doc. Only a test named for a broken pipe is missing.
  - quote: `No ExifTool spawn, pipe or timeout tests were found by name in `crates/exiftool`. *Needs:* add those cases, or record that the existing tests cover them.`
  - evidence: crates/exiftool/src/lib.rs:578 `a_command_is_read_up_to_its_marker_or_times_out`, :617 `a_dead_exiftool_is_replaced`, :637 `an_exiftool_that_exited_while_idle_is_replaced` (the first two since 88e780b8, the third added in 94c4dec0 on 2026-11-26).

**Owner decisions:**

- {"line":22,"question":"Is D-061 still waiting on an owner decision, or did MOUNT_POINTS_PLAN's owner decisions 3, 6 and 9 settle it, leaving only the mapping-versus-refusal choice for volume paths in shell_form?","context":"docs/plans/MOUNT_POINTS_PLAN.md:22-33 records owner decisions on D-061 (6: the verbatim volume path is its own anchor; 9: form_of stays). Its work package 6 (:108) recommends refusing a volume form in shell_form and dropping the GetVolumePathNamesForVolumeNameW mapping, but \"the mapping stays in the plan, as the owner decided, until they say so\". Since 2026-12-03 the plan also says NTFS_MFT_SCAN_PLAN builds part of it differently. shell_form is still not in the code (git grep shell_form crates -> none). Lines 22 and 56 should name exactly which decision is still open."}
- {"line":39,"question":"Does the 10afeaf19e shot reference, recorded 2026-11-30 after Phase 10, count as the post-Phase-10 QML shots check, or must the working tree still be compared against f4bbb48419?","context":"tools/shots/reference/10afeaf19e was recorded from the committed tree (85282063). compare_shots.py uses the newest reference by default and refuses one whose fixture hashes differ, so f4bbb48419 may no longer be usable."}
- {"line":50,"question":"Should DOC-072 be closed, now that both cited figures were removed rather than given a source?","context":"94c4dec0 removed the ~3× HDD order figure and the 0.8 s pairs pass figure from crates/catalog/src/work.rs. The entry asks for a source \"for each remaining figure\", and none remains in it."}

## DATABASE.md 1-474

agent a32376e1a4be39d28

**Summary:** The vendor and benchmark research is intact, but much of the catalog description is stale. It predates the size plan (order_key and files_order dropped, 79 GB estimate obsolete), the CLI's removal (`gallery` is the app), the removal of the in-memory PDQ index, and the first-import work built after the record commit (FAST_FIRST_IMPORT_PLAN is built, not planned). Several counts and one section reference are also wrong.

- L3 [stale-commit-or-date] The header vouches for eed7b881, but things the doc describes have changed since. The FAST_FIRST_IMPORT work landed: set-aside indexes, settled writes, migrations v3 and v4. The figures in the RocksDB study no longer match HEAD.
  - quote: `> Record: content as of commit `eed7b881`, 2026-12-09.`
  - evidence: `git log eed7b881..HEAD -- crates/catalog` shows 34674adb (a first import sets its indexes aside), 1f962907, 856bea70, d1dd589e and 77b557b0. New files: crates/catalog/src/migrations/v3_deferred_ddl.sql and v4_link_triggers_unsorted.sql (at eed7b881 only v2 existed). pub/pub(crate) fns in crates/catalog/src: 599 at eed7b881, 636 now. #[test] in crates/catalog: 343 then, 365 now.
- L27 [status-stale] The 79 GB estimate and its breakdown describe the schema before the size plan. On 2026-11-26 that plan interned folders and volumes, coded the columns and dropped `order_key` and `files_order`; files and links were split on 2026-12-03. The carried catalog went from 426.3 MiB to 192.7 MiB for 715,152 files (~283 B per file, about 19 GB at 70M). 'About three times PLAN §6's 20–30 GB' no longer holds.
  - quote: `**About 79 GB at 70M, at today's ratio.** The live catalog (`D:\PhotoGallery\catalog\catalog.sqlite`, checked   2026-11-13) is 261 MB for 230,812 files, ~1,130 B per file`
  - evidence: d7c09621 (2026-11-26) 'Catalog: the size plan — interned folders and volumes, coded columns, the NTFS name key' ('426 MiB to 193 MiB'). docs/plans/CATALOG_SIZE_PLAN.md:14 (G3: 192.7 MiB from 426.3 MiB). ae11be8c (2026-12-03) 'files and links split'. `git grep order_key -- crates` finds only test helpers; baseline.sql has no order_key or files_order.
- L30 [missing-symbol] `order_key` and the `files_order` index no longer exist; the size plan removed them. The `pdq.rs:118` cite is also wrong. In crates/analysis/src/pdq.rs:118 is DCT code. The stored layout is crates/model/src/pdq.rs:120-121 (`BLOB_BYTES = ORIENTATIONS * HASH_BYTES`).
  - quote: `PDQ hashes, `pdq.rs:118`) and `order_key` (117 B on average, `CATALOG_SIZE_PLAN.md`), stored in `files` and again in `files_order`: ~234 B per file,   ~16 GB at 70M.`
  - evidence: crates/catalog/src/baseline.sql has neither `order_key` nor `files_order`; d7c09621 dropped them (CATALOG_SIZE_PLAN.md:374 'Indexes removed: files_order …'). crates/model/src/pdq.rs:120 '/// The bytes the kept orientations are stored as (`analysis.pdq_dihedral`)'; baseline.sql:42.
- L32 [wrong-value] The file is 900 lines, and was already 900 lines at the record commit eed7b881.
  - quote: ``crates/query/src/lib.rs` (670 lines)`
  - evidence: `wc -l crates/query/src/lib.rs` = 900; `git show eed7b881:crates/query/src/lib.rs | wc -l` = 900.
- L33 [wrong-behavior] The grid reads more than files and analysis. It joins mfolders, links, files, folders, analysis, ratings, file_writes, border_marks, verdicts and fixes.
  - quote: `facet counts, folder counts, name order, joins of `files` and   `analysis``
  - evidence: crates/catalog/src/browse/read/scope.rs:12-13 (SCOPE_FROM: mfolders, links INDEXED BY links_mn, files); grid.rs:42-46 (folders), grid.rs:57-70 (FILE_JOINS: analysis, ratings, file_writes, border_marks, verdicts, fixes).
- L39 [wrong-behavior] `gallery` is the app. The library's command line was removed: the app imports and makes thumbnails in the background itself, and the other writing process is `pg-driver` (the developer's headless runner) or a second instance.
  - quote: `- **Two processes write the same file** at once: the app and `gallery` (import, thumbs).`
  - evidence: crates/gallery/src/main.rs:1-2: '`gallery`: the photo gallery. It opens the app's window … The library's command line is gone; its developer uses are `pg-driver`'. Removed in dce78ba0 (2026-11-25, 'Headless driver replaces the CLI'). crates/driver/tests/two_instances.rs.
- L52 [status-stale] The catalog now keeps counters with triggers too: `folders.present`, maintained by the `folders_present_*` triggers, and the `counts` row. The folder tree still runs `count(*) … GROUP BY folder_id` over `links` and does not read `folders.present`. The doc should say option 1 is half built.
  - quote: `Keep the counts up to date in the transaction (the thumbnail cache already does this with triggers)`
  - evidence: baseline.sql:310 ('`present` is the count of this folder's present links … kept exact by the `folders_present_*` triggers'), :324, :1018 (CREATE TABLE counts); added in 8689275a (2026-12-01). crates/catalog/src/browse/read/tree.rs:11-13 (FOLDER_COUNTS still GROUP BY folder_id).
- L54 [wrong-value] `list_grid` is a method, `Catalog::list_grid`. 'Tens of GB' no longer fits: a grid `Entry` is now 80 bytes with no strings, so 70M entries are ~5.6 GB, somewhat more during the keyed sort.
  - quote: `- **The grid must page.** `browse::list_grid` (`crates/catalog/src/browse/read/grid.rs`) reads the whole scope into a `Vec`: 2.2 s for 189k rows (2026-11-01), minutes and   tens of GB at 70M.`
  - evidence: crates/catalog/src/browse/read/grid.rs:178 `pub fn list_grid(&self, …) -> Result<Vec<Entry>>` inside `impl Catalog`; crates/model/src/grid.rs:76 `assert!(size_of::<Entry>() == 80, …)`; grid.rs:251-257 (keyed sort holds (Value, Entry) pairs).
- L55 [missing-symbol] `order_key` no longer exists. The grid's order is `mf.key, path_name_key(l.name), l.id`, served by `links_mn`, so a keyset over that triple replaces it. Line 197 says the same and has the same problem.
  - quote: `Keyset paging on `order_key`, plus a sparse in-RAM table of every ~1000th key for the scrollbar`
  - evidence: crates/catalog/src/browse/read/grid.rs:278 'ORDER BY mf.key {dir}, path_name_key(l.name) {dir}, l.id {dir}'; baseline.sql:487 links_mn; CATALOG_SIZE_PLAN.md:474-475 ('keyset paging on `order_key` becomes `(mid, key, id)`').
- L99 [missing-symbol] The `order_key` column and its index are gone. The path-ordered index now is `links_mn(mid, missing, path_name_key(name))`. Line 124 ('and `order_key`, to a lesser degree') has the same stale name.
  - quote: `(BLAKE3 hashes; `order_key` follows path order, so it is less random)`
  - evidence: baseline.sql:487; d7c09621.
- L160 [renamed-or-moved] There is no `query.rs` with SQL. The run-time SQL builder is the pg-query crate (crates/query/src/lib.rs); crates/model/src/query.rs only holds the types. 'The app and `gallery`' is one program: the other process is `pg-driver`.
  - quote: `server process to start, find and stop from both the app and `gallery`, a port of `query.rs`'s SQL`
  - evidence: `git ls-files | grep /query.rs$` → crates/model/src/query.rs only, no SELECT/WHERE in it; SQL in crates/query/src/lib.rs. crates/gallery/src/main.rs:1-2.
- L203 [wrong-value] The counted facets now include verdicts as well.
  - quote: `2. The facet columns (the counted facets: type, extension, border class; plus the rating, date and size filters)`
  - evidence: crates/query/src/lib.rs:233-243 `enum Counted { Types, Exts, Borders, Verdicts }`; added in 650fc1d7 (2026-12-05, 'Verdict plan step 5: search, filters, facets and the verdict sort').
- L204 [wrong-behavior] No in-memory PDQ index exists any more. Since 2026-11-15 a pairing pass after the import runs a sort-and-probe join and stores the pairs in `pdq_pairs`.
  - quote: `Rebuilt from the catalog at startup, like the PDQ index.`
  - evidence: 0b821268 (2026-11-15) message: 'The in-memory PDQ index and the inline pairer go.' crates/dedup/src/join.rs:1-3 (sort-and-probe join, 'instead of a random-access index').
- L211 [status-stale] This was done. The size plan dropped `order_key`: folders are interned in `mfolders`, and the name key is an expression index, `path_name_key(name)` in `links_mn`. It was measured (G1, G3) in CATALOG_SIZE_PLAN.md, not in §8.
  - quote: `~17 GB of the ~79 GB. Storing it only in the index (a covering index, or `WITHOUT ROWID` keyed by it) or shortening it (folder id + name key instead of the full folder key per file) would save most of that. To be measured in §8.`
  - evidence: d7c09621; CATALOG_SIZE_PLAN.md:5-19 (G1: expression index 1.23x on lookups; G3: 426.3 → 192.7 MiB); baseline.sql:301, :487.
- L241 [broken-link] TIER2_ANN_BAKEOFF_PLAN.md has no section with that title.
  - quote: `The approximate-index comparison (TIER2_ANN_BAKEOFF_PLAN.md "Nearest-neighbour search, first attempt")`
  - evidence: docs/plans/TIER2_ANN_BAKEOFF_PLAN.md:124 '## First attempt: invalid (5M synthetic vectors, 2026-10-31)'.
- L242 [status-stale] PLAN §9 decision 5 says the redo is planned and has not run yet. 'Being redone' implies it is in progress.
  - quote: `comparison is being redone (PLAN §9 decision 5).`
  - evidence: docs/plans/PLAN.md:429-431 ('Open: the redo is planned at 50k rows … it has not run yet').
- L297 [wrong-value] 79 GB comes from the pre-size-plan ratio of ~1,130 B per file. Today's schema is about a quarter of that (see line 27).
  - quote: `A synthetic catalog with 70M rows, the same schema (~79 GB at today's ratio;`
  - evidence: CATALOG_SIZE_PLAN.md:14 (192.7 MiB / 715,152 files); §9 A at ~325 B per record for files and links.
- L299 [status-stale] Part of this has been measured. §9 measured indexes built after a bulk load at 25M and 100M. FAST_FIRST_IMPORT_PLAN measured the app's path with the deferred set built after the walk (M1–M4, at 1M, 5M and 25M) and built it (rows 4, N, K: a 64 MiB walk cache).
  - quote: `- Import batches with every index in place at 50M+ rows; then sorted batches, a larger cache, and indexes built after.`
  - evidence: FAST_FIRST_IMPORT_PLAN.md:18-38 (M1–M4 measured 2026-12-09; rows 4, K, N built).
- L300 [status-stale] `order_key` was removed and the replacement was measured in CATALOG_SIZE_PLAN.md (G1, G3). This item is done.
  - quote: `- `order_key` stored once or shortened (§4): size and grid speed.`
  - evidence: d7c09621; CATALOG_SIZE_PLAN.md:10-16.
- L302 [missing-symbol] No `pending()` read exists in the catalog. The import's work lists (`pending_import`, `pending_borders`, …) became paged keyset reads (`Oracle`) in the bounded-memory work.
  - quote: ``pending()``
  - evidence: `git grep "fn pending(" -- crates/catalog` → only rebuild.rs:169 (a file check) and a test helper; 8689275a changed `pub fn pending_import(&self, …) -> Result<WorkList<WorkItem>>` to `pub(crate) fn pending_import(…) -> Result<Oracle<WorkItem>>`; crates/catalog/src/keyset.rs.
- L308 [wrong-value] The grid's statement reads 10 tables.
  - quote: `a grid page with all its joins (7 tables)`
  - evidence: crates/catalog/src/browse/read/grid.rs:276 (`SCOPE_FROM` = mfolders, links, files; `FOLDER_JOIN` = folders; `FILE_JOINS` = analysis, ratings, file_writes, border_marks, verdicts, fixes).
- L428 [status-stale] This is now built. The owner chose V2 with W on 2026-12-09. A first import sets `files_to_import` and `files_present_order` aside, writes settled rows and builds the set after the walk. A stopped first import continues on that path (R1–R3, 2026-12-10).
  - quote: `- **What A would take in the app** (bulk mode on an empty catalog, or only some indexes deferred) is planned in   `FAST_FIRST_IMPORT_PLAN.md`, with the measurements that come first.`
  - evidence: FAST_FIRST_IMPORT_PLAN.md:26 (D1 decided: V2 with W), :27-38 (steps 1–5, T, H, J, K, L, N built 2026-12-09), :42-44 (R1–R3 built 2026-12-10); commits 34674adb, 1f962907, 856bea70.
- L442 [renamed-or-moved] The file is docs/webclient/WEB_CLIENT.md, not under docs/plans/, so the bare name does not resolve next to this doc.
  - quote: `decided in `WEB_CLIENT.md``
  - evidence: `git ls-files docs | grep WEB_CLIENT.md` → docs/webclient/WEB_CLIENT.md; the decision is at :30 and :187-188.
- L450 [wrong-value] 599 was the pub plus pub(crate) function count at eed7b881; it is 636 at HEAD. Migrations v3 and v4 have also been added: 106 lines of migration SQL, against 12 then.
  - quote: `About 1,600 lines of SQL and 599 functions in `pg-catalog``
  - evidence: `git grep -E "^\s*pub(\(crate\))? fn " eed7b881 -- crates/catalog/src | wc -l` = 599; the same at HEAD = 636; `wc -l crates/catalog/src/migrations/*.sql` = 106.
- L451 [wrong-value] baseline.sql has 31 indexes, but 14 of them are partial, not 13 (the same count at eed7b881). The 5 on expressions is correct.
  - quote: `The 31 secondary indexes (13 partial, 5 on expressions)`
  - evidence: Partial (WHERE) indexes in crates/catalog/src/baseline.sql: analysis_file_hash, analysis_pixel_hash, analysis_failed, border_sides_class, verdicts_rejected, file_writes_ready, file_writes_failed, file_writes_parked, file_failures_live, folders_directory, files_to_import, files_present_order, files_borders_due, files_unpaired = 14 (awk count 31 total, 14 partial at both eed7b881 and HEAD).
- L473 [status-stale] The gallery's own SQLite path has since run on the real E:, though only partly. On 2026-12-09/10 the V2 first import was stopped at 12,654,803 of ~97.6M files.
  - quote: `any engine on the real E: rather than the synthetic volume.`
  - evidence: FAST_FIRST_IMPORT_PLAN.md:41 (M6: 'paused, then stopped by closing the app at 12,654,803 of E:'s ~97.6M files'); afd26f42.

**Owner decisions:**

- {"line":27,"question":"Which basis should the size-at-70M estimate use now: CATALOG_SIZE_PLAN's G3 copy (192.7 MiB for 715,152 files, before the files/links split), §9's synthetic bench A (~325 B per record, files and links only, no analysis), or a new measurement of the live catalog on today's schema?","context":"The 79 GB figure and its ~1,130 B per file predate the size plan and the files/links split. The live catalog could not be re-measured here (no reads of D:\\PhotoGallery allowed)."}
- {"line":201,"question":"Should the folder tree read the trigger-kept `folders.present` instead of `count(*) … GROUP BY folder_id` over `links`? That would make option 1 'counters kept in the transaction' done for unfiltered folder counts.","context":"`folders.present` is exact and kept by the `folders_present_*` triggers (baseline.sql:310), but browse/read/tree.rs:11-13 still scans `links_fm`. FIRST_IMPORT_FOLLOWUPS_PLAN W9 proposes batching those same triggers, so both use and cost are open."}
- {"line":304,"question":"Is 'choosing between RocksDB and sharded SQLite' still open, now that V2 (single-file SQLite with deferred indexes and settled writes) is built? Or should §8's RocksDB/sharded measurements be marked as on hold?","context":"FAST_FIRST_IMPORT_PLAN D1 chose V2 with W on 2026-12-09, and R4/R5 (per-batch trigger work, pipelined writer) are the next steps there. DATABASE.md §8 and the RocksDB study still frame the next decision as RocksDB against sharded SQLite."}

## EXIFTOOL_RUST_REWRITE_DESIGN.md 1-497

agent a4db053f7a5f35911

**Summary:** Mostly current. The dumped and counted figures match meta.json, census.txt and ExifTool 13.64's source, and the Record header and status still hold. Six issues are stale or wrong: exiftool-rs has since moved to ExifTool 13.66 upstream; the System-group line range is short; the module sizes are non-blank lines, not lines; the name counts disagree by 2; \"six fields\" does not match pg-metadata's four-field result; and the consumer note leaves out photo-gallery's other writers (pg-metadata's orientation patch and Perl ExifTool through pg-exiftool).

- L406 [status-stale] "it ports 13.60" is now true only of the local fork branch the measurements used. Upstream exiftool-rs was re-based on 13.64 on 2026-12-06 and then moved to 13.66 (release v1.1.0, 2026-12-07). The precondition "re-based on 13.64" was met and then passed, so the stand-in now follows a newer ExifTool than this design's 13.64 reference.
  - quote: `**exiftool-rs as a faster stand-in** for Perl only after it is re-based on 13.64 (it ports 13.60) and shown to   agree with Perl on the corpus.`
  - evidence: D:/GitHub/exiftool-rs: origin/main = 75097e3 "Release 1.1.0: follows ExifTool 13.66" (tag v1.1.0, 2026-12-07); 3306215 "port: version 13.64" and 1dbd4d0/2fa6d79 (13.64 oracles), 2026-12-06; `git show origin/main:Cargo.toml` description says "a faithful Rust port of Perl ExifTool 13.66". The fork branch `optimization` (7aef5ff, which contains 9d78ca4) still says 13.60 in its Cargo.toml. The Justfile still pins exiftool_version := "13.64".
- L159 [wrong-value] In ExifTool 13.64 the System-group tag definitions run beyond line 1508. Line 1508 is only the opening of FilePermissions, whose definition starts at 1509. FileAttributes (1553), FileDeviceID, FileDeviceNumber, FileInodeNumber and FileHardLinks (1605-1607), FileUserID, FileGroupID, and FileBlockSize/FileBlockCount (1636-1637) are also `1 => 'System'`.
  - quote: `ExifTool's System group (`ExifTool.pm` 1320–1508) comes from these`
  - evidence: `git show 13.64:lib/Image/ExifTool.pm | grep -n "1 => 'System'"` in D:/GitHub/exiftool gives lines 1321 to 1637. Line 1508 is `FilePermissions => {` and its Groups line is 1509.
- L78 [wrong-value] These figures count non-blank lines, not lines. In 13.64 the 225 .pm files hold 329,263 lines but 319,809 non-blank lines. Nikon.pm has 14,496 lines (14,196 non-blank), Canon 12,245 (12,041), Sony 11,968 (11,769). The non-blank counts match the doc's figures exactly.
  - quote: `ExifTool 13.64's `lib/Image` is 225 modules and 320K lines. The largest are Nikon (14.2K lines), TagLookup (14.2K, writing's index), Canon (12.0K), Sony (11.8K), NikonCustom (11.4K) and the French language module (11.3K;`
  - evidence: In D:/GitHub/exiftool at tag 13.64 (3d7a0538), `git show 13.64:<file> | wc -l` summed over lib/Image/**/*.pm gives 329263. `grep -c -v '^\s*$'` gives 319809. Per module: Nikon 14196, TagLookup 14172, Canon 12041, Sony 11769, NikonCustom 11388, Lang/fr 11271 (all non-blank).
- L494 [contradiction] The doc's own figures disagree. If all 21,586 listed names are in the dump and the dump has 1,593 more, it has 23,179 distinct names. Line 84 (and commit e4f0577f) gives 23,177. check.py counts both from the same `names` set (shortcuts included), so either 2 listed tokens are missing from the dump (check.py's "in -list only" was 2, not 0), or one of the three numbers is wrong.
  - quote: `Every tag name `exiftool -list` prints (21,586) is in the dump; the dump has 1,593 more, the SubDirectory and hidden   entries `-list` leaves out.`
  - evidence: eval/exiftool-dump/check.py: `names` collects tag and shortcut names. The output prints `distinct names {len(names)}`, `listed by -list`, `in the dump only` and `in -list only`. |names| = |listed| - |only_list| + |only_dump|, so 21,586 + 1,593 - 0 = 23,179, not 23,177. The figures could not be recomputed under the no-execution rule.
- L55 [wrong-value] pg-metadata's reader result (`Meta`) has four fields: orientation, rating, taken and frames. It had the same four at the doc's commit 94c4dec0. No count of what it reads gives six: it reads ten source tags (Orientation, two percent and two star ratings, five dates) plus the frame count. The same "six fields" is repeated at line 413.
  - quote: `A purpose-built reader (photo-gallery's pg-metadata, six fields)`
  - evidence: crates/metadata/src/lib.rs:38-53 `pub struct Meta { orientation, rating, taken, frames }`. `git show 94c4dec0:crates/metadata/src/lib.rs` has the same four `pub` fields. No bench in crates/bench measures pg-metadata, so the measured workload cannot be traced.
- L467 [other] pg-codec's rewriters are not photo-gallery's only metadata writers. pg-metadata has its own in-place EXIF orientation patcher (`patch_orientation`). Ratings and added orientations are written by Perl ExifTool, through the pg-exiftool `-stay_open` driver that pg-writeback calls. That runtime dependency on Perl ExifTool is the one the engine's writing phase would replace.
  - quote: `photo-gallery's own writers (pg-codec's rewriters) stay until phase 5.`
  - evidence: crates/metadata/src/orientation.rs:62 `pub fn patch_orientation` ("adding one is a job for ExifTool"). crates/exiftool/src/lib.rs:1-3 (pg-exiftool: ExifTool kept running for rating, EXIF orientation and metadata-copy writes). crates/writeback/Cargo.toml:22 depends on pg-exiftool. crates/writeback/src/lib.rs:1 ("ratings as `XMP:Rating` (ExifTool)"). crates/codec/src/rewrite.rs:1-4 (pixel rewrites that copy metadata).

**Owner decisions:**

- {"line":10,"question":"Should the reference stay at Perl ExifTool 13.64, or move to 13.66? Upstream exiftool-rs now follows 13.66.","context":"The design, the committed dump (eval/exiftool-dump, meta.json exiftool_version 13.64) and the Justfile pin (exiftool_version := \"13.64\") all use 13.64. Upstream exiftool-rs ported 13.64 on 2026-12-06 and released v1.1.0 following 13.66 on 2026-12-07 (75097e3). Its stand-in role (line 406) depends on both sides matching. Either the reference and the dump are bumped to 13.66, or the stand-in is pinned to an exiftool-rs commit that ports 13.64 (for example 23687c9 or nearby). The local ExifTool clone (D:/GitHub/exiftool) has no 13.65 or 13.66 tags fetched."}
- {"line":463,"question":"Is replacing photo-gallery's Perl ExifTool driver (pg-exiftool, used by pg-writeback for rating, orientation and metadata-copy writes) part of the planned consumer adapter, and if so in which phase?","context":"The Consumers section plans only a read adapter in pg-metadata and keeps pg-codec's rewriters until phase 5. It does not mention that photo-gallery runs Perl ExifTool at run time for writes through crates/exiftool (pg-exiftool) from crates/writeback. Whether the engine's phase-5 writing is meant to retire that driver is a scope choice the doc does not record."}

## GPU_BATCHED_ENCODER_PLAN.md 1-114

agent a57d18bf876df9aeb

**Summary:** The plan's text and its record header are current with the harness: eval/jpeg-encoder has not changed since 7bdfde57. Several sections are still stale. The status says nothing is committed, the status date is old, and the doc names a cpu_reference.cpp that does not exist. The Interface and Pipeline sections differ from the code as built: there is no stride field, chroma is set per context, coefficients are stored in natural order, and stuffing positions come from per-word counts. The code reference for the thumbnail chroma points at the wrong file.

- L114 [status-stale] "Nothing committed" is false: the harness and this plan were committed in 83fbd5cd (2026-11-18) and changed in 12 later commits up to 7bdfde57.
  - quote: `Not done: Phase 2 (optimized tables), the 2^32-bit offset path, and integration into the app. Nothing committed.`
  - evidence: git log -- eval/jpeg-encoder lists 83fbd5cd 2026-11-18 "Batched GPU baseline JPEG encoder (eval) and its plans", then a646817b, e1476675, 01951d60, 22940ebc, 1b361db7, ea0db5ae, 60644284, 30a6faa7, d4908be4, 94c4dec0, 3ee33730, 7bdfde57. git ls-files eval/jpeg-encoder lists README.md, build.ps1, encode_gpu.cu, encode_gpu.h, test_encoder.cpp.
- L114 [wrong-behavior] The 64-bit offset path is implemented. What is missing is a test that reaches 2^32 bits. The harness README says exactly this.
  - quote: `the 2^32-bit offset path`
  - evidence: encode_gpu.cu:327-335 put_bits takes uint64_t wbase/bitpos; k_pack (426-441) uses uint64_t pos = off[g] - off[bbase[i]]; the scan output off is uint64_t (770). README.md:147-148: "The code uses 64-bit offsets, but no test reaches 2^32 bits."
- L67 [missing-path] No cpu_reference.cpp exists, now or in any commit. The entropy oracle is libjpeg's jpeg_write_coefficients, called from test_encoder.cpp. Status line 106 already says this, so the two parts of the doc contradict each other.
  - quote: `A CPU reference (`cpu_reference.cpp`) encodes the same quantized coefficients that the    GPU produced`
  - evidence: git log --all -- '*cpu_reference*' returns nothing. test_encoder.cpp:522 jpeg_write_coefficients(&c, arrays); test1_entropy at test_encoder.cpp:627; README.md:54-58.
- L31 [wrong-value] The descriptor has no stride field. The row stride is always width*3 with no padding.
  - quote: `plus a descriptor array with, per image, the buffer offset, width, height and stride`
  - evidence: encode_gpu.h:46-50: EgpuImage { uint64_t offset; uint32_t width; uint32_t height; `/* row stride is width * 3 bytes, no padding */` }. encode_gpu.cu:156 indexes `((uint64_t)yy * m.w + xx) * 3`.
- L32 [wrong-behavior] Chroma sampling is set per context, not per image, so one batch cannot mix 4:2:0 and 4:4:4. Only sizes can vary within a batch.
  - quote: `The batch may mix sizes and sampling.`
  - evidence: encode_gpu.h:40 EgpuOptions.chroma_420 is a context option; encode_gpu.cu:964 c->c420 = o->chroma_420; encode_chunk uses c->c420 for every image (693). EgpuImage has no sampling field.
- L34 [other] The context also takes a pixel budget, which controls internal sub-batching (default 2^26 pixels), and a keep_coefficients flag. The plan does not mention either, and the sub-batching happens inside the API rather than in the caller.
  - quote: `create a context once with the chosen quality, chroma and device`
  - evidence: encode_gpu.h:38-44 EgpuOptions {quality, chroma_420, device, pixel_budget, keep_coefficients}; encode_gpu.cu:888-902 greedy sub-batching under c->budget; README.md:132-134 deviation 2.
- L46 [wrong-behavior] Quantized coefficients are stored in natural (row-major) order. The zigzag reordering happens in the entropy stage. Only the DQT header tables are written in zigzag order.
  - quote: `round half away from zero, store int16 in zigzag order.`
  - evidence: encode_gpu.cu:5 "quantize -> int16 natural order"; 300-304 coef[g * 64 + nat]; encode_block reads blk[c_zz[k]] (363); encode_gpu.h:85 "each block is 64 int16 values in natural (row-major) order".
- L56 [wrong-behavior] The implementation counts 0xFF bytes per 32-bit word and takes the prefix sum over those word counts, not over per-byte flags.
  - quote: `Compute output positions by a prefix sum    over per-byte 0xFF flags, and write the stuffed bytes.`
  - evidence: encode_gpu.cu:455-465 k_wcount counts FF bytes per word; 809-813 exclusive_scan over wff (W+1 words); 472-473 comment: "positions come from the exclusive prefix sum of per-word FF counts, so no per-byte scan is needed."
- L43 [wrong-behavior] The level shift is listed under stage 1 (pad and colour), but the code does it in the DCT kernel. The colour stage stores unsigned 8-bit planes.
  - quote: `Level-shift by −128.`
  - evidence: encode_gpu.cu:4-5 stage list ("dct : level shift, float separable 8x8 DCT"); 282 s[t] = (float)src[...] - 128.0f in k_dct; 187 k_colour writes clamp_u8 values.
- L42 [wrong-behavior] The downsampling follows libjpeg's h2v2_downsample. Each chroma sample is rounded to 8 bits, then four are summed with an alternating 1,2 bias and shifted right by 2. This is not a plain average.
  - quote: `Downsample chroma by 2×2 averaging for 4:2:0.`
  - evidence: encode_gpu.cu:199-211 (comment "libjpeg h2v2_downsample: each Cb/Cr sample is 8-bit before averaging, sum + bias (1,2,1,2,... across the row), shift right by 2").
- L21 [wrong-value] Image sizes are capped at 65500 per side (libjpeg's JPEG_MAX_DIMENSION). Larger images return EGPU_ERR_SIZE.
  - quote: `Any image size, including sizes that aren't multiples of 8 or 16.`
  - evidence: encode_gpu.h:22-24 #define EGPU_MAX_DIM 65500u; encode_gpu.cu:1031-1035 rejects width/height outside 1..EGPU_MAX_DIM; README.md:75-76 (65501x1 and 1x65501 return EGPU_ERR_SIZE).
- L5 [status-stale] Two problems. (1) The doc is no longer only a plan: the harness was implemented and committed (83fbd5cd, 2026-11-18), and the Status section says so. (2) GPU_BATCH_FEASIBILITY.md does not leave encode open. It decides to write our own batched encoder and points to this plan.
  - quote: `Status: plan, 2026-11-17. Companion to `GPU_BATCH_FEASIBILITY.md`, which chose nvJPEG for decode and left encode open.`
  - evidence: git log 83fbd5cd 2026-11-18; GPU_BATCH_FEASIBILITY.md:136-137 "nvJPEG's encoder is single-image, and no GPU encoder in our set is batched. We will write one (see GPU_BATCHED_ENCODER_PLAN.md)"; :147 "4. Encode thumbnails with our batched baseline encoder."
- L101 [stale-commit-or-date] The section's date is older than its own content. It reports the 2026-11-18 criterion change, and its text was last edited on 2026-11-28 (7bdfde57). The harness itself was first committed on 2026-11-18.
  - quote: `## Status (2026-11-17)`
  - evidence: Line 109 "made one-sided on 2026-11-18"; git show 7bdfde57 edits this section (2026-11-28); git log 83fbd5cd 2026-11-18 is the harness's first commit; the last change to eval/jpeg-encoder is 7bdfde57 (2026-11-28).
- L109 [contradiction] "Test 6" uses the harness README's numbering, where test 6 is the quality test. In this plan's Validation list, item 6 is Throughput and quality is item 4. A reader of this doc can mistake which test is meant.
  - quote: `so test 6's PASS at q90 is post hoc`
  - evidence: Plan lines 73 (4. Quality) and 79 (6. Throughput); test_encoder.cpp:1029 "test 6: quality vs libjpeg-turbo", 1171 "test 7: throughput"; README.md:78.
- L112 [other] This is the only deviation the Status lists, but the implementation departs from the plan in other ways too. Coefficients are kept in natural order, not zigzag. Stuffing positions come from per-word 0xFF counts. Sub-batching happens inside the API under a pixel budget. The level shift is in the DCT stage. The entropy oracle is libjpeg, not cpu_reference.cpp. The validation set has extra tests: coefficient agreement and the test-8 DCT diagnostic.
  - quote: `Deviation from the plan's padding rule: blocks wholly outside the image grid are coded as libjpeg does`
  - evidence: README.md:124-137 (Deviations, including sub-batching); encode_gpu.cu:5, 282, 472-473, 888-902; test_encoder.cpp:522, 738, 1304.
- L99 [renamed-or-moved] encode.rs only defines a JpegEncoder that takes a Chroma parameter (Half or Full). The thumbnail's 4:2:0 choice is made in crates/render/src/maker.rs. The app also encodes at 4:4:4 elsewhere: q95 for the Yandex search transcode.
  - quote: `the app's current thumbnail encoder is 4:2:0; see `crates/codec/src/encode.rs``
  - evidence: crates/codec/src/encode.rs:15-41 (enum Chroma, JpegEncoder::new(quality, chroma)); crates/render/src/maker.rs:178 JpegEncoder::new(JPEG_QUALITY, Chroma::Half) with JPEG_QUALITY = 85 (maker.rs:121); crates/render/src/transcode.rs:12-20 Chroma::Full at q95.
- L94 [status-stale] The harness has already addressed this risk. The context takes a pixel budget (default 2^26 pixels) and splits batches internally. The doc still reads as if a pixel budget is needed but missing.
  - quote: `Batch memory grows with total pixels. Batch size needs a pixel budget, not only a count.`
  - evidence: encode_gpu.h:42 pixel_budget "0 = 64 Mi pixels (2^26)"; encode_gpu.cu:888-902 greedy split; README.md:72 (test 4 with a 50k-pixel budget), 132-134.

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
- L125 [wrong-behavior] The desktop has been split into seven crates. pg-desktop now holds only Main/TestHooks (`pg.gallery.app`) and its shell. The image providers are in pg-desktop-search, the GPU device in pg-desktop-media, and the QML is spread over each crate's `qml/`. Seven crates link Qt (cxx-qt), and the bridge attributes are `#[expect]`, not allows.
  - quote: `- `desktop` (`pg-desktop`, a library): the desktop app, Qt 6 Quick over CXX-Qt: the window, the QML (`qml/`, one   flat folder), the image providers and the GPU device. The only crate that links Qt.`
  - evidence: crates/desktop/src/lib.rs:1-4 ("the other QML modules and the rest of the window are in the area crates it links: pg-desktop-shared, pg-desktop-media, pg-desktop-gallery, pg-desktop-search and pg-desktop-library, over pg-desktop-core"); crates/desktop-search/src/providers.rs; crates/desktop-media/src/gpu_device.rs; QML in crates/desktop{,-shared,-gallery,-search,-library}/qml; deny.toml:60 cxx-qt wrappers list all seven crates; crates/desktop/src/lib.rs:9-13 #[expect(unsafe_code)] / #[expect(unreachable_pub)].
- L60 [contradiction] Line 6 says the list runs "from the bottom up", and line 194 says no crate depends on one below it. But render depends on jobs, which is listed after render (line 73).
  - quote: `- `render` (`pg-render`): the display images made from the files`
  - evidence: crates/render/Cargo.toml:16 `pg-jobs = { path = "../jobs" }`; tools/crate-layers.txt `render: codec jobs metadata model platform video span`.
- L52 [missing-symbol] pg-exiftool has no `program` item. The program is the `Program` type (`Program::from_env`), and the lookup itself is `pg_env::exiftool_program`.
  - quote: `and which program it is (`program`: `PG_EXIFTOOL`, else `exiftool` on `PATH`)`
  - evidence: crates/exiftool/src/lib.rs:89-98 `pub struct Program(OsString)` with `from_env() -> Program(pg_env::exiftool_program())`; crates/env/src/lib.rs:311 `pub fn exiftool_program()`.
- L28 [wrong-behavior] `names::disk_path_of` (canonical bytes to verbatim path) is a second public route, and production code in crop, import and thumbs calls it.
  - quote: `A stored path reaches the disk through `names::disk_path` alone (the verbatim form on Windows, which keeps a   folder ending in a dot or a space)`
  - evidence: crates/platform/src/names.rs:97-105 (`disk_path` calls `disk_path_of`); callers crates/crop/src/lib.rs:842,932, crates/import/src/lib.rs:511, crates/thumbs/src/lib.rs:762, crates/thumbs/src/placeholders.rs:340,367.
- L72 [wrong-behavior] `core` is the Catalog type: its connection, settings, WAL and Readers. The lifecycle (locks, path rules, version marks) is `lifecycle.rs`. `impl Catalog` blocks are also in modules the list leaves out: lifecycle, open, removal, cursors, deferred, upgrade, tx.
  - quote: ``browse`, `queue`, `dups`, `pair`, `inbox`, `ledger`); `core` is the lifecycle.`
  - evidence: crates/catalog/src/core.rs:1-5 ("The catalog's type, Catalog: its connection, its path rules and its hold on the file ... Every other concern's methods are in its own module's impl Catalog (roots, lookup, work, borders, browse, queue, dups, inbox, ledger, lifecycle's and the rest)"); crates/catalog/src/lifecycle.rs:1-2; `git grep -l '^impl Catalog' crates/catalog/src`.
- L77 [renamed-or-moved] pg-thumbcache has no `Cap` type. The cap is `pg_model::cache::ThumbCap`, which phase H moved into pg-model.
  - quote: `capped in bytes (`Cap`, which the front ends read from their own input).`
  - evidence: crates/model/src/cache.rs:6 `pub struct ThumbCap(i64)`; crates/thumbcache/src/lib.rs:55 `use pg_model::cache::ThumbCap`; commit 8e96dbd4 ("H: the shared model types (ThumbCap, ...) live in pg-model").
- L62 [renamed-or-moved] `THUMBS_VERSION` is not render's. It lives in the version registry, `pg_model::versions`, and the registry says no crate re-exports one.
  - quote: `(`maker`, whose `MakeError` says   whether a file couldn't be read or doesn't decode, and `THUMBS_VERSION`)`
  - evidence: crates/model/src/versions.rs:40 `pub const THUMBS_VERSION`; versions.rs:19 "Owners name these constants as pg_model::versions::NAME; no crate re-exports one"; crates/render/src/maker.rs:137 refers to it as `pg_model::versions::THUMBS_VERSION`.
- L92 [missing-symbol] `run_each` no longer exists. Commit dce78ba0, when the driver replaced the CLI, removed it. `lanes` now has `plan` and `assign`.
  - quote: `(`lanes` decides the lanes from the roots' drives and `run_each` runs a command over them,`
  - evidence: `git log -S'fn run_each' -- crates/library` shows dce78ba0 last. crates/library/src/lanes.rs public fns: `plan`, `assign`.
- L123 [status-stale] The log subcommands now also include `steps`, `units`, `windows` and `trace` (HEAD 96717839 added `windows` and `trace --course`). The driver also has a `sample` subcommand, which the text does not mention.
  - quote: ``pg-driver log` reads a run file   (`open`, `summary`, `tail`)`
  - evidence: crates/driver/src/main.rs:160-218 `enum LogCommand { Open, Summary, Tail, Steps, Units, Windows, Trace }`; main.rs:142 `Sample`.
- L135 [wrong-value] pg-testkit now depends on pg-env, pg-log, pg-platform and pg-span. It also holds the tracing test capture (`capture`, `capture_records`, `assert_coverage`), `holder` and `inputs`, which the bullet does not mention.
  - quote: `Its one   internal dependency is `pg-platform`, with the `testing` feature`
  - evidence: crates/testkit/Cargo.toml:15-23; tools/crate-layers.txt `testkit: env log platform span`; crates/testkit/src/lib.rs:14-16.
- L139 [other] pg-bench also has examples that build on every OS (`first_import_probe`, `jpeg_read_bench`, `png_read_bench`). Only the callgrind benches are Linux-only.
  - quote: `- `bench` (`pg-bench`): the callgrind benches (`benches/ir.rs`), built on Linux only.`
  - evidence: `git ls-files crates/bench` lists crates/bench/examples/first_import_probe.rs, jpeg_read_bench.rs, png_read_bench.rs, read_bench/mod.rs.
- L148 [missing-symbol] `pg_app::reexport` was removed in 8e96dbd4. The shared types moved to pg-model, and pg-app has no reexport module.
  - quote: `and a documented layer boundary (`pg_app::reexport`, which the desktop uses because it does not depend on `catalog`, `library`, `jobs`, `thumbcache`, `yandex` or `codec`) keeps its re-exports.`
  - evidence: `git show 8e96dbd4` removes crates/app/src/reexport.rs and `pub mod reexport;`; crates/app/src/lib.rs has no reexport module; `git grep pg_app::reexport crates` matches only this README.
- L150 [status-stale] More test-support features exist in production crates now: `pg-borders` `fault`, `pg-thumbcache` `fault`, `pg-app` `fault`, `pg-driver` `fault`, `pg-platform` `testing`, `pg-desktop` `qt-thread-test`, plus `pg-catalog`/`pg-dbfile` `instrumented` (the verification build).
  - quote: `Today: `pg-codec` `fixture`, `pg-catalog` `fixture`, `pg-writeback` `fault`.`
  - evidence: [features] in crates/borders/Cargo.toml (fault), crates/thumbcache/Cargo.toml (fault), crates/app/Cargo.toml (fault), crates/driver/Cargo.toml (fault), crates/platform/Cargo.toml (testing), crates/desktop/Cargo.toml (qt-thread-test), crates/catalog/Cargo.toml and crates/dbfile/Cargo.toml (instrumented).
- L153 [wrong-value] FOREIGN_CRATES now also contains `desktop-shared`.
  - quote: `No `extern "system"` or `extern "C"` block outside `pg-platform`, `trace`, `video` and `desktop` (the crates that bind a native library; `FOREIGN_CRATES` in `tools/boundaries.py`).`
  - evidence: tools/boundaries.py:85 `FOREIGN_CRATES = {"platform", "trace", "video", "desktop", "desktop-shared"}`.
- L159 [wrong-behavior] The Linux image has the Qt kit. check.py runs `cargo test --workspace` and `just qmltest`, so it covers the desktop crates as well. The usual entry point is `just check-linux` (tools/linux.py check), which also mounts /head and the caches. Line 160, "The desktop app builds only here" (Windows), is stale for the same reason.
  - quote: `It runs `docker/check.py` in CI's order. It covers every crate except the desktop app.`
  - evidence: docker/check.py:2-7 (CI's Linux job: `just lint`, `just deny`, `just modgraph`, `just test`, `just qmltest` ..., PG_QT_DIR from the image's QMAKE) and :113 `cargo test --workspace`; Justfile:115 "qt_version is the Qt kit for the Linux container"; Justfile:243 `check-linux`.
- L169 [wrong-behavior] The pin is written once, in the Justfile. docker/Dockerfile only takes it as a build argument (`ARG CARGO_MODULES_VERSION`, which tools/linux.py passes in).
  - quote: `It is pinned in `docker/Dockerfile` and the Justfile (`cargo_modules_version`, which `just modgraph` checks and installs at the pin).`
  - evidence: docker/Dockerfile:18 `ARG CARGO_MODULES_VERSION`, :127 `cargo install --locked cargo-modules --version ${CARGO_MODULES_VERSION}`; Justfile comment at :186-191 ("CI reads it from here too ..., as the container does (tools/linux.py build args), so a bump is this one line").
- L175 [missing-symbol] `Purpose::code` no longer exists. The only `Purpose` is the picker's enum in desktop-shared, and it has no `code`. Numeric `code()`s today include `Level::code`, `Ext::code`, `Format::code`, `Verdict::code` and `TraceOp::code`.
  - quote: ``code()` gives a number only (`Level::code`, `Purpose::code`).`
  - evidence: `git grep -n 'fn code' -- crates`: model/src/notice.rs:124 (Level), media.rs:87/159, format.rs:61, verdict.rs:57, volume.rs:20, detection.rs:35, span/src/trace.rs:84; crates/desktop-shared/src/bridges/picker_state.rs:11 `pub enum Purpose` has no code.
- L183 [wrong-value] The function that writes the environment is `set_env` (private, in `pg_platform::audio`), not `set_process`. ENV_READERS lists two entries: the registry's one reader `pg_env::process` and `set_env`. It does not list "the registry's two functions".
  - quote: `is `pg-platform`'s `set_process`, called through `audio::prefer_pulseaudio_if_pipewire_fails`; the registry's two functions are the only other reads, listed in `ENV_READERS` with their headers.`
  - evidence: crates/platform/src/audio.rs:40 `unsafe fn set_env(name: &str, value: &str)`, :31 call; tools/boundaries.py:64-73 ENV_READERS = {crates/env/src/lib.rs: (`pub fn process(`), crates/platform/src/audio.rs: (`unsafe fn set_env(`)}.
- L189 [renamed-or-moved] pg-client has no `text` module. The words are in pg-wording (`Message`, `render`, the Fluent files).
  - quote: ``pg_client::text` words it, and both front ends render it.`
  - evidence: crates/client/src/lib.rs modules: controller, facets, features, grid, image, input, keys, layout, picks, read, results, revision, sort, tree, viewport (no text); crates/wording/src/message.rs:814 `pub fn render(message: &Message)`.
- L190 [wrong-value] `disk_path` takes `PathRules` by value. Production code also uses `names::disk_path_of`, which turns a whole canonical path into the verbatim form.
  - quote: `only through `pg_platform::names::disk_path(&PathRules, &RulePath)``
  - evidence: crates/platform/src/names.rs:97 `pub fn disk_path(rules: PathRules, path: &RulePath) -> PathBuf`, :103 `pub fn disk_path_of(canonical: &[u8])`; callers in crop, import, thumbs (see line 28 finding).
- L203 [wrong-value] platform depends on env and model. yandex depends on model and platform. log depends on env, model, platform and span. The leaves are also env, sqlite, volume and testrng, not only model and container.
  - quote: ``platform`, `client` and `yandex` depend on `model` alone, `span` on   `platform` alone, `dbfile` on `platform` and `span`, and `log` on `model`, `platform` and `span`.`
  - evidence: tools/crate-layers.txt: `platform: env model`, `yandex: model platform`, `log: env model platform span`, and leaves `env:`, `model:`, `sqlite:`, `volume:`, `container:`, `testrng:`.
- L206 [wrong-value] pg-desktop no longer depends on render or span. It depends on app, client, the six desktop area crates, env, log, model, platform, trace and wording. The driver crate is `driver`, not `dev`. gallery depends on desktop and env, not platform.
  - quote: `It depends on `app`, the application layer the window uses, and on   `client`, `log`, `model`, `platform`, `render`, `span`, `trace` and `wording``
  - evidence: tools/crate-layers.txt: `desktop: app client desktop-core desktop-gallery desktop-library desktop-media desktop-search desktop-shared env log model platform trace wording`, `gallery: desktop env`, `driver: ...`.
- L211 [wrong-value] The rusqlite wrappers include pg-sqlite. The cxx-qt wrappers are all seven desktop crates.
  - quote: `SQLite in   `catalog`, `query`, `dbfile` and `thumbcache`; `ureq` in `yandex`; FFmpeg in `video`; the image codecs in   `codec` (the test fixtures included, and the few crates named there); `cxx-qt` in `desktop``
  - evidence: deny.toml:82 `rusqlite` wrappers [pg-catalog, pg-query, pg-dbfile, pg-thumbcache, pg-sqlite]; deny.toml:60 `cxx-qt` wrappers [pg-desktop, cxx-qt-lib, pg-desktop-core, pg-desktop-gallery, pg-desktop-library, pg-desktop-media, pg-desktop-search, pg-desktop-shared].
- L241 [missing-path] crates/cli no longer exists. dce78ba0 ("Headless driver replaces the CLI") deleted it, so `cli/src/dups.rs`, `cli/src/borders.rs` and `cli/src/lib.rs` (row 243) are gone. The dups report has no successor, and `pg-driver borders` is the border detector over a pipe.
  - quote: ``dups` with its report in `cli/src/dups.rs`, and the borders report in `cli/src/borders.rs``
  - evidence: `git log --diff-filter=D -- crates/cli/src/lib.rs` shows dce78ba0; `git ls-files crates/cli` is empty.
- L247 [renamed-or-moved] These moved into the desktop area crates. Row 248, "desktop/src/* (the rest) → the same paths", is also stale, since most of desktop/src moved to desktop-core, desktop-shared, desktop-gallery and so on.
  - quote: `| `desktop/src/yandex.rs`, `library.rs`, `animation.rs`                                            | `desktop/src/bridges/` (the Qt bridges)`
  - evidence: crates/desktop-search/src/yandex.rs and bridges/yandex_bridge.rs; crates/desktop-library/src/library.rs and bridges/library_bridge.rs; crates/desktop-media/src/animation.rs and bridges/animation_bridge.rs; crates/desktop/src now holds only bridges.rs, lib.rs, shell.rs, test_hooks.rs.
- L260 [wrong-value] The write-back test makes its folders under `scratch_library` (`run_folder("scratch_library", ...)`). The video test (line 275, `scratch_video`) does the same. The module docs of both test files carry the same stale names.
  - quote: `works on generated files in the temp folder's `scratch_rate` (`PG_TEST_DIR` moves it)`
  - evidence: crates/library/tests/writeback.rs:80 `pg_testkit::run_folder("scratch_library", prefix)`, :145 `run_folder_with("scratch_library", "writeback", ...)`; crates/library/tests/video.rs:72,87 `run_folder("scratch_library", ...)`.
- L269 [wrong-behavior] There is now a static build (`PG_FFMPEG_STATIC`, Windows only) in which FFmpeg is linked in and no DLL is loaded or copied.
  - quote: `Nothing links FFmpeg: `pg-video` loads its DLLs at run time by full path (`crates/video/src/ffi/load.rs`)`
  - evidence: crates/video/build.rs:104-114 ("The static build (PG_FFMPEG_STATIC ...): FFmpeg is linked in, so there are no DLLs to copy or load"); crates/video/src/ffi/load.rs `cfg(pg_ffmpeg_static)`.
- L291 [renamed-or-moved] A debug build reads the QML from each desktop crate's `qml` folder, not only crates\desktop\qml.
  - quote: `It reads the QML from `crates\desktop\qml` instead of the copy compiled into it`
  - evidence: crates/desktop/src/bridges/live_reload.rs:1 ("Debug builds read the QML from each desktop crate's qml folder"); Justfile build recipe comment ("reads the QML from each desktop crate's qml folder"); Justfile:74 deploy passes five --qmldir folders.
- L297 [wrong-behavior] The lint tools are now pinned. `_lint-tools` fails unless cargo-deny, cargo-machete, cargo-modules, just and uv are at the Justfile's versions, and ruff and markdownlint come from `just lint-tools-setup`. The suggested install is `cargo install --locked <tool> --version <pin>`.
  - quote: ``just lint` needs `cargo binstall cargo-machete` once, and `just deny` needs `cargo binstall cargo-deny` once.`
  - evidence: Justfile:154 `lint-tools-setup`, :163-167 `_lint-tools` (check_lint_tools.py with --cargo-deny/--cargo-machete/--just/--cargo-modules/--uv), :172 `lint: _qt _lint-tools`, :180 `deny: _lint-tools`; tools/check_lint_tools.py:78-81 install hints.
- L298 [wrong-value] Qt (cxx-qt) is in the seven desktop crates, and SQLite's wrappers include pg-sqlite.
  - quote: `(Qt in `pg-desktop` alone, the image codecs in `pg-codec`, SQLite in `pg-catalog`, `pg-query`, `pg-dbfile` and `pg-thumbcache`)`
  - evidence: deny.toml:60-61 (cxx-qt and cxx-qt-lib wrappers list pg-desktop-* crates), deny.toml:82 (rusqlite wrappers include pg-sqlite).
- L302 [missing-path] The copy goes in a fresh temporary folder `target/qmllint-<random>` (one per module), not `target/qmllint`.
  - quote: `(`tools/lint_qml.py` says why it lints a copy of the module in `target/qmllint`)`
  - evidence: tools/lint_qml.py:70 `tempfile.mkdtemp(prefix="qmllint-", dir=REPO / "target")`.
- L331 [wrong-behavior] The rebuild now moves the old file aside to `.replaced[.n]` at its Start phase, before the copy, and builds the new file at `<catalog>.building`. The path is empty until the Swap (`rename_no_replace`). A crash in between is resumed from the `<catalog>.rebuild` manifest; the old catalog is not left at the name. There is no hard link or flushed copy.
  - quote: `a new catalog is made beside it, the rows are copied into it with their ids, and the old file is kept beside the name (`catalog.sqlite.replaced`, with its sidecars; a hard link, or a flushed copy where the volume has no links). The new file then takes the name in one rename, so the path holds a catalog at every step: a failure or a crash before the rename leaves the old catalog there.`
  - evidence: crates/catalog/src/rebuild.rs:6-7 ("The first free .replaced[.n] name is recorded and the main file is moved to it"), :1232-1233 `write_manifest` then `move_aside` in `start`, :1349-1356 `move_aside` (move_parts), :1896 ("the path is free once the old file is moved"), :22-24 (resume from the manifest).
- L344 [contradiction] The schema is now at version 4 through migrations v2 to v4, so a catalog at version 2, 3 or 4 is this build's or is migrated, not refused. Only a version above this build's (`CATALOG_SCHEMA_VERSION` = 4) is refused, as line 328 says.
  - quote: `Development catalogs from before this reset (any version above 1) are refused.`
  - evidence: crates/model/src/versions.rs:62 `CATALOG_SCHEMA_VERSION: i64 = 4`; crates/catalog/src/migrations/v2_placeholder_marks.sql, v3_deferred_ddl.sql, v4_link_triggers_unsorted.sql.
- L349 [wrong-behavior] No idle priority exists. Every background pass runs at BelowNormal, the only background class (line 393 says so too).
  - quote: `Background work runs below normal priority (thumbnails at idle)`
  - evidence: crates/platform/src/priority.rs:8-13 `enum Priority { Normal, BelowNormal }` ("Below normal ... The one background class, for every pass"); crates/library/src/shared.rs:322 and coordinator.rs:1463 use `Priority::BelowNormal`.
- L359 [wrong-behavior] Without `--create`, the driver refuses a home whose catalog folder is missing, so this first command fails on a fresh dev home.
  - quote: `& $d run --home $devHome --add 'D:\PhotoGallery\datasets\pinterest' | Out-Host   # add a folder, run the passes until quiet`
  - evidence: crates/driver/src/main.rs:69-71 (`run`'s `--create`: "Makes the home's catalog folder when it is missing. Without it a missing home is refused."), same on status/remove/write.
- L406 [wrong-behavior] A cache at a newer version is left alone, not started over. Only another (older) version or a differing schema starts over.
  - quote: `A file of another version, layout or catalog is started over (its     cap kept)`
  - evidence: crates/model/src/versions.rs:50-53 on CACHE_VERSION: "A cache at another version, or whose schema differs from this build's, starts over ... A newer one is left alone."
- L414 [wrong-behavior] There is no separate panic log. A failed thumbnail decode is a `tracing::warn!` from the image provider, which goes to the run file under `logs`.
  - quote: `until that pass,     the cell is blank and a line goes to the panic log.`
  - evidence: crates/desktop-search/src/providers.rs:249 `tracing::warn!("image {kind:?} {id}: ...")` for a provider error, :93 the warn when dropping fails; crates/desktop-core/src/panic_log.rs:1-6 (panics go to the run's file).
- L418 [broken-link] BORDERS.md no longer exists. It was moved to docs/temp/ and then deleted.
  - quote: `a port of a Python prototype that is not in this repo; BORDERS.md   "Border cleaning")`
  - evidence: `git log --diff-filter=DR -- '*BORDERS.md'`: ce1622ac renamed docs/BORDERS.md to docs/temp/BORDERS.md; 2190251b "Delete BORDERS.md". `git ls-files | grep -i borders.md` is empty.
- L427 [other] A missing line break joins the **Library** bullet to the end of the **Borders** bullet. The Library item then reads as part of Borders and does not render as its own bullet.
  - quote: `without importing the files again.- **Library**: the folders added (`roots` table).`
  - evidence: crates/README.md:427, the text as written.
- L550 [status-stale] The window reads more hook options than are listed: `--grid-keys`, `--mascot`, `--log`, `--log-view`, `--lane-rows`, `--inbox`, `--inbox-expand`, `--locale`, `--dev` and `--yandex-fixture`.
  - quote: ``--size=<px> --select=<n> --view=<n>   --viewer-keys=LBNHK+1<>r<n>v<n>e --zoom=<x> --menu=views --apply-view=<name> --query=<json> --sort=<json> --filters=1   --borders=1 --library=1 --save-view=1 --find-similar=<path> --yandex-preview=<n> --add-folder=<path> --save-crops=<folder>   --screenshot=<png> --wait=<s>``
  - evidence: crates/desktop-shared/src/command_line.rs:26-58 `OPTIONS` (query, sort, apply-view, size, filters, borders, dev, select, view, viewer-keys, grid-keys, zoom, menu, mascot, library, save-view, find-similar, yandex-preview, yandex-fixture, add-folder, save-crops, log, log-view, lane-rows, inbox, inbox-expand, screenshot, wait, locale); crates/desktop/src/test_hooks.rs:138 `grid_key` (L, R, U, D).

**Owner decisions:**

- {"line":344,"question":"Should the paragraph on development catalogs \"from before this reset\" be dropped, now that the schema has real migrations (v2..v4)? Or should it be reworded to say which pre-reset catalogs are still refused, and how?","context":"CATALOG_SCHEMA_VERSION is 4 and catalogs at 2..4 are valid. The old wording, \"any version above 1 are refused\", contradicts that. Whether pre-reset catalogs, which had higher numbers (the code tests use pre-v18), still need a note is the owner's call."}
- {"line":6,"question":"Where should the six desktop area crates and pg-sqlite and pg-testrng sit in the bottom-up crate list? Should the list follow tools/crate-layers.txt's order exactly, since render→jobs already breaks the current order?","context":"Line 194 promises that dependencies only point up the list, and tools/crate-layers.txt is the checked source of that order. Mirroring it, or pointing to it instead of keeping a second order, is a doc-structure decision."}

## FONT_FALLBACK_PLAN.md 1-271

agent ae9fb83789dc73cb6

**Summary:** The plan is still unimplemented: there is no qtbase fork, no vendor/README Qt section, no tools/qt/ and no --shared mode, and the app-side facts hold (Theme.symbolFamily and emojiFamily, the split HUD and toast emoji, "Views ▾"). Its Qt environment has gone stale since the app moved to Qt 6.12.1 the day after it was written. The 6.12.0 kit and source paths no longer exist, the line numbers are 6.12.0's, and the fork base is v6.12.0. There are also smaller errors: the wrong parent hash for 48754c84, a wrong QtBuildInternalsExtra.cmake path, the log category for 'Populate family', and bug links on the test JIRA host.

- L107 [wrong-value] 02eb7133 is not 48754c84's parent. The parent is ae71082a. 02eb7133 is the last commit before it that touched code; the four commits between them change only docs/plans.
  - quote: `The app at `48754c84`'s parent (`02eb7133`)`
  - evidence: `git log -1 --format='%H %P' 48754c84` gives parent ae71082a99ba412ed81b08a5b847f4bd65353880. `git log --oneline 02eb7133..48754c84` lists 9d9a34ae, f6b901aa, 6908af66, ae71082a and 48754c84. `git diff --stat 02eb7133 ae71082a` touches only docs/plans/*.md.
- L100 [missing-path] The prebuilt kit has no lib/cmake/Qt6/QtBuildInternalsExtra.cmake. The file is in lib/cmake/Qt6BuildInternals/.
  - quote: `its `mkspecs/qconfig.pri`    and `lib/cmake/Qt6/QtBuildInternalsExtra.cmake` list the features`
  - evidence: Glob lib/cmake/**/QtBuildInternalsExtra.cmake under C:/Qt/6.12.1/msvc2022_64 finds only lib/cmake/Qt6BuildInternals/QtBuildInternalsExtra.cmake. mkspecs/qconfig.pri does exist.
- L101 [status-stale] C:/Qt/6.12.0/msvc2022_64 is no longer a full prebuilt kit. It holds only Qt Mcp leftovers (Qt6Mcp.dll, QmlPreviewMcpServer.exe) and no Qt6Gui.dll. Commit a5f48b78 (2026-11-27), the day after this plan, moved the app's kit to 6.12.1, and C:/Qt/6.12.1/msvc2022_64 has Qt6Gui.dll and qml.exe.
  - quote: `Copy the prebuilt kit (`C:/Qt/6.12.0/msvc2022_64`) to a scratch folder, replace its `Qt6Gui.dll``
  - evidence: `ls C:/Qt/6.12.0/msvc2022_64/bin/Qt6Gui.dll` gives 'No such file'. bin holds QmlPreviewMcpServer.exe, Qt6Mcp.dll and Qt6Mcpd.dll. Justfile:142 has `qt_version := "6.12.1"`, and tools/build_static_qt.py:42 has `QT_VERSION = "6.12.1"` (git log -S: a5f48b78 'Bump the pins to their latest releases, and Qt to 6.12.1').
- L264 [missing-path] The 6.12.0 source tree is no longer on disk. C:/Qt/6.12.0 holds only msvc2022_64 (Mcp leftovers). The installed source is C:/Qt/6.12.1/Src/qtbase, and every file listed exists there.
  - quote: `Qt 6.12.0 source, `C:/Qt/6.12.0/Src/qtbase``
  - evidence: `ls C:/Qt/6.12.0` shows only msvc2022_64. Glob */Src/qtbase/src/gui/text/qfontengine.cpp under C:/Qt finds only C:/Qt/6.12.1/Src/... In 6.12.1, qplatformfontdatabase.h, windows/qwindowsdirectwritefontdatabase.cpp, windows/qwindowsfontdatabasebase.cpp, plugins/platforms/windows/qwindowsintegration.cpp and offscreen/qoffscreenintegration.cpp all exist.
- L54 [wrong-value] Every line number in this section and its reuses (lines 83, 87, 142, 145) is for 6.12.0. That source is no longer installed, and the app now uses 6.12.1. In 6.12.1 the cited code is at different lines: ensureFallbackFamiliesQueried :2013 (doc :2010), the qt_fallbacksForFamily call :2019 (doc :2016), static fallbacksForFamily :708 (doc :706), QPlatformFontDatabase::fallbacksForFamily :636-706 with ensurePopulated at :658 (doc :653-656), application fallbacks prepended at :722-723 (doc :720-721), loadEngine's family-list branch :843-855 (doc :841-853), the findFont fallbacks pass from about :2772 (doc :2767-2850), the emoji colour-font check :2721-2736 (doc :2719-2722), QWindowsDirectWriteFontDatabase::fallbacksForFamily :391-405 (doc :383-392). The GDI QWindowsFontDatabase::fallbacksForFamily is at :1170-1180 in 6.12.1, as the doc says. The described behaviour is unchanged in 6.12.1: four parts in order, Segoe UI Emoji / Tahoma / try-fonts plus Segoe UI Emoji and Symbol, the mutex held, the cache key (family, style, styleHint, script), every family populated.
  - quote: `All of it is in qtbase, `src/gui/text`, at 6.12.0:`
  - evidence: grep -n in C:/Qt/6.12.1/Src/qtbase/src/gui/text/qfontengine.cpp (2011, 2013, 2019), qfontdatabase.cpp (636, 658, 708, 713, 716, 722-723, 843-855, 2721-2736, 2775), windows/qwindowsdirectwritefontdatabase.cpp (391-405) and windows/qwindowsfontdatabase.cpp (1170-1180). The 6.12.0 lines can't be rechecked: that source is absent.
- L215 [status-stale] The release build and CI now pin Qt 6.12.1, so a fork branch at v6.12.0 would not match the Qt that tools/build_static_qt.py unpacks or the kit PG_QT_DIR names. The plan's own Updates bullet says the fork's base tracks the newest release of the pinned minor version.
  - quote: ``github.com/darktorres/qtbase`, a branch at the `v6.12.0` tag with the phases' commits`
  - evidence: tools/build_static_qt.py:42 `QT_VERSION = "6.12.1"`; Justfile:142 `qt_version := "6.12.1"`; commit a5f48b78 (2026-11-27).
- L39 [wrong-behavior] 'Mapping characters' and 'Unmapped character' come from qt.text.font.cmap, but 'Populate family:' comes from the DirectWrite database's qt.qpa.fonts category (lcQpaFonts). The log needed both categories.
  - quote: ``qt.text.font.cmap` logged the trigger: `Mapping characters in "Views ▾"`, `Unmapped character "25be"`, then   `Populate family` for each family`
  - evidence: C:/Qt/6.12.1/Src/qtbase/src/gui/text/qfontengine.cpp:37 defines lcTextFontCmap "qt.text.font.cmap" (messages at :2130, :2228, :2250). windows/qwindowsdirectwritefontdatabase.cpp:126 has `qCDebug(lcQpaFonts) << "Populate family:"`.
- L16 [broken-link] Four of the six bug links point at bugreports-test.qt.io, Qt's test JIRA instance, while QTBUG-85919 and QTBUG-129849 use the canonical bugreports.qt.io. The same mixed host is used at lines 72-73, 267, 269 and 270.
  - quote: `[QTBUG-110935](https://bugreports-test.qt.io/browse/QTBUG-110935)`
  - evidence: Lines 16, 72, 73, 267, 269, 270 use <https://bugreports-test.qt.io/browse/...>; lines 75, 268, 271 use <https://bugreports.qt.io/browse/...>. I did not fetch either host (no network checks allowed).

**Owner decisions:**

- {"line":98,"question":"Should Phase 0 prototype on v6.12.0 (reinstall the 6.12.0 kit and source, so the measurement at 02eb7133 matches that commit's Qt pin) or on v6.12.1 (the app's current Qt, the only kit and source installed)?","context":"Step 1 checks out v6.12.0, step 3 copies C:/Qt/6.12.0/msvc2022_64, and step 4 measures the app at 02eb7133, whose Justfile pins qt_version 6.12.0 and which still has PG_TRACE (removed in 094bc085 on 2026-11-30 in favour of the run file's `startup` event). Since a5f48b78 the app pins 6.12.1. The 6.12.0 kit is now only Qt Mcp leftovers with no Qt6Gui.dll, and its source is gone. A 6.12.1 prototype would need the app measured at a commit built for 6.12.1, with stage times read from the `startup` event, not PG_TRACE=1."}

## FIRST_IMPORT_FOLLOWUPS_PLAN.md 518-937

agent a228fb452726c5691

**Summary:** Lines 518-937 are largely current: none of the code they cite has changed since 856bea70 (only the driver and log crates changed after it), and the figures, file:line citations, constants and cross-plan references check out. There are seven issues. The substantive ones: D13's \"Prepare builds them\" ignores R6's continuation exception; D8 says \"the third INSERT trigger\" though there are four; V3's list of crates that 856bea70 changed omits app, bench and driver; and V6 misstates log retention. Three smaller ones are a misattribution and two ambiguous references.

- L575 [wrong-behavior] Today's code no longer always builds owed indexes in Prepare. Since R6 (in 856bea70, the very build this plan rests on), Prepare leaves them owed when a requested walk will continue the first import, and that walk takes them over and keeps them set aside. That is exactly the stopped E: import's case: this plan itself says its next start keeps both indexes aside and builds them at the walk's end (line 713). D4 now applies only when no continuation will take them over.
  - quote: `When a walk is stopped or crashes before its set-aside indexes are built, today's rule (D4, decided 2026-12-09) builds them in Prepare, before the catalog opens.`
  - evidence: crates/catalog/src/open.rs:367-378 (`if owed && !crate::deferred_ddl::left_to_a_continuation(&conn, rules)?` before `build_orphaned`); crates/catalog/src/deferred_ddl.rs:284-305 ("`prepare` then leaves them owed (R6) ... Otherwise `prepare` makes them (D4)"); crates/scan/src/run.rs:228-233; 856bea70 commit message: "R6: ... Prepare leaves owed builds to a walk continuing a first import."
- L531 [contradiction] The flush's two inserts fire four INSERT triggers, not three. Besides the two aggregate triggers and `links_unpark_writes_new` there is `links_file_inserted` (AFTER INSERT ON links), which is W2's subject. The plan's own W2 row says "the four INSERT triggers".
  - quote: `The third INSERT trigger, `links_unpark_writes_new`, stays under every option`
  - evidence: crates/catalog/src/baseline.sql:776 (`links_file_inserted AFTER INSERT ON links`), :858, :1039, :1262; redefined in crates/catalog/src/migrations/v4_link_triggers_unsorted.sql:14-25 and :77-82; the plan's line 95 (W2): "the four INSERT triggers"; FAST_FIRST_IMPORT_PLAN.md:346 "the four single-trigger savings".
- L690 [wrong-value] The list of crates that 856bea70 changed is incomplete. It leaves out `app`, which had substantial changes (app.rs, catalogs.rs, library.rs, mount_watch.rs, ~300 lines), as well as `bench` and `driver`. The same list appears in the V3 row at line 182.
  - quote: `It changed `desktop`, `desktop-gallery`, `desktop-core`, `desktop-shared`, `catalog`, `scan`, `span`, `log`, `jobs` and `library`.`
  - evidence: `git show --stat 856bea70` touches crates/app/src/{app.rs,catalogs.rs,library.rs,mount_watch.rs}, crates/bench/examples/first_import_probe.rs and crates/driver/src/main.rs, in addition to the ten crates listed.
- L747 [wrong-behavior] The cleanup does not trim logs to the newest 20. `KEEP_NEWEST` 20 run files are never deleted, whatever their age. Older run files are deleted only once they are also older than `RETENTION_MS` (90 days). Only traces and stacks are trimmed by count (`KEEP_SIDE_FILES` 5). The conclusion that five ordinary runs remove this trace still holds; the claim about the log does not.
  - quote: `cleanup trims (traces for the newest 5 runs, logs for the newest 20)`
  - evidence: crates/log/src/pipeline/file.rs:47-55 (`KEEP_NEWEST` 20 "kept whatever their age", `KEEP_SIDE_FILES` 5, `RETENTION_MS` 90 days); `sweep_runs` :597-606 skips the newest 20 and then deletes only runs older than `RETENTION_MS`.
- L614 [other] The provenance is misattributed. The code says these two shortcuts come from rows L and R2 of FAST_FIRST_IMPORT_PLAN, and that D7's widening was deliberately not applied to them ("Not kept"). D2 and D7 decided the set-aside indexes, not these shortcuts.
  - quote: ``crates/catalog/src/deferred_ddl.rs:237-240` keeps both "keyed to a catalog with no files", from `FAST_FIRST_IMPORT_PLAN.md` D2 and D7.`
  - evidence: crates/catalog/src/deferred_ddl.rs:236-240: "**Not kept: the reads by identity skipped (L) and the relist's probe skipped (R2).** ... Both stay keyed to a catalog with no files (`ScanLease::began_empty`)"; crates/catalog/src/seen.rs:54-63 cites row R2.
- L922 [other] Ambiguous: five IDs are listed, but "the three" does not say which share the bump. Per the O2 row (line 150), the shared `SCHEMA` bump is G1, O11 and O2. O14 and O27 are not part of it.
  - quote: `G1 with O14, O27, O11, O2 (one record-schema bump for the three)`
  - evidence: docs/plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md:150 (O2): "One record-schema bump (`SCHEMA`, `crates/log/src/pipeline/record.rs:25`, now 2) shared with G1 and O11, made in Order step 2"; record.rs:25 `pub const SCHEMA: u64 = 2;`.
- L928 [other] Ambiguous: "N" here is W7's symbol for the mean stored name length, defined only inside the W7 row. Elsewhere the plan uses N as an ID (`MULTI_DRIVE_LANES_PLAN.md` N, FAST_FIRST_IMPORT step N), so a reader can take it for a task.
  - quote: `W7 on the probe with E:'s widths, and N on the E: catalog if the user agrees`
  - evidence: docs/plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md:99 (W7 Next: "N is measured by a read-only `avg(length(name))` sample of the E: catalog"); line 35 uses "Workers (N, `MULTI_DRIVE_LANES_PLAN.md` N2)".

**Owner decisions:**

- {"line":575,"question":"Should D13 be reframed now that R6 already keeps a stopped first import's owed builds out of Prepare? The question that remains is the case where no continuation takes them over, for example C6's quit during the end-of-walk builds.","context":"open.rs:367-378 and deferred_ddl.rs:284-305 skip Prepare's build when `left_to_a_continuation` holds. run.rs:244-252 stamps `finish_scan` only after `build_set_aside`, so a quit during a complete walk's builds may also leave the scan unfinished and the request pending. In that case today's code would hand the builds to a full re-walk rather than make Prepare wait. The case D13 argues about (\"the next start would wait for them\") may therefore not arise as stated. Which premise D13 should rest on is the owner's call."}

## GPU_BATCH_FEASIBILITY.md 1-161

agent a09e6c21868ae51b2

**Summary:** Moderately stale. The verdicts and the measured figures it cites still match JPEG_DECODERS.md, and no GPU decoder is in the app. But several facts are wrong or out of date: the viewer's thread count (6, not t12), the analyze.rs anchor, the fast_image_resize pin (moved 2026-11-23), jpeggpu described as 'our fork', the colour-stage behaviour and the 'until the colour stage is added' line, the encoder's 'we will write one' status, 'decision 3' where the licence is decision 4, the docs/gpu.md history, and an open verification (parajpeg serialization) that the pinned 8e2c53a already settles.

- L14 [wrong-value] The app's viewer runs parajpeg on 6 threads, not 12. `parajpeg-t12` is the eval harness's 12-thread decoder name. The app's equivalent is `parajpeg-t6`.
  - quote: `The viewer decodes one image at a time with parajpeg's CPU threaded decode   (`parajpeg-t12`).`
  - evidence: crates/render/src/maker.rs:170 `pub const VIEWER_THREADS: usize = 6;` (unchanged since 9942ff1b, 2026-11-14, so before this doc was written). Maker::new uses Decoder::with_full_threads(VIEWER_THREADS) (maker.rs:176). docs/reference/JPEG_DECODERS.md:222-223 and :235 say 'parajpeg 6 (chosen)'. eval/jpeg-decoders/harness_linux.py:30 lists parajpeg-t1/t6/t12 as harness names.
- L15 [wrong-value] The line anchor is stale. analyze.rs:142 is now the doc comment of `Analyzer::analyze` ('from its header alone: no pixels are decoded'). The rule is at analyze.rs:217 and the constants live in pg-model. The anchor was right at 94c4dec0^, moved in 94c4dec0 itself, and moved again in later commits (00e13c0d, e686e698, 094bc085, 3ee33730). Also, '512x320' reads as width x height, but the rule is long side ≥ 512 and short side ≥ 320.
  - quote: `The hashing decode is scaled to at least 512x320 (`crates/analysis/src/analyze.rs:142`)`
  - evidence: git grep: crates/analysis/src/analyze.rs:217 `let min = MinSize::Sides(DECODE_MIN_LONG, DECODE_MIN_SHORT);` in hash_decoded. crates/model/src/analysis.rs:169 `DECODE_MIN_LONG: usize = 512`, :171 `DECODE_MIN_SHORT: usize = 320`. `git show 94c4dec0:crates/analysis/src/analyze.rs` puts the rule at line 137; in 94c4dec0^ it was at line 142.
- L3 [stale-commit-or-date] The header is right that the doc's text last changed at 94c4dec0; e8b2db6e only added the header. But several things the record vouches for changed after that commit or were already different at it. The analyze.rs anchor shifted, and the fast_image_resize pin moved on 2026-11-23. Several findings below follow from that, so the content no longer holds as of 94c4dec0.
  - quote: `> Record: content as of commit `94c4dec0`, 2026-11-26.`
  - evidence: git log 94c4dec0..HEAD -- crates/analysis/src/analyze.rs shows 00e13c0d, e686e698, 094bc085, 3ee33730. Cargo.toml:166 pins fast_image_resize at 32516f40 (6a8ec301, 2026-11-23).
- L26 [wrong-value] No jpeggpu fork exists. The eval builds upstream nolmoonen/jpeggpu at a pinned commit and applies a local patch. No darktorres/jpeggpu appears anywhere in history.
  - quote: `| jpeggpu (our fork)                           |`
  - evidence: eval/jpeg-decoders/sources.py:34 pins (<https://github.com/nolmoonen/jpeggpu>, "3ae7ac0..."). eval/jpeg-decoders/README.md:12 describes `patches/jpeggpu.patch` against nolmoonen/jpeggpu. `git log --all -S'darktorres/jpeggpu'` is empty.
- L26 [other] Ambiguous in a way that makes the claim wrong: we cannot relicense jpeggpu's GPL-3.0 code. The intended meaning, per decision 4 and line 88, is that the app's own licence can change to be GPL-compatible.
  - quote: `GPL-3.0 (we can change it)`
  - evidence: eval/jpeg-decoders/patches/LICENSE-jpeggpu.txt is the GPL v3 text. Line 88 says 'we can change the app's licence'.
- L41 [wrong-value] This pairs figures from two different files. The 29 dB default is the 4:2:0 phone photo, which the flag brings to 61 dB. The 64 dB is pin-base420-1mp, whose default was 50 dB, not 29.
  - quote: `nvJPEG's default chroma upsampling differs from libjpeg-turbo's (about 29 dB on 4:2:0). Its `NVJPEG_FLAGS_UPSAMPLING_WITH_INTERPOLATION` flag brings it to about 64 dB on the 4:2:0 test file.`
  - evidence: docs/reference/JPEG_DECODERS.md:393-394: '64 dB on pin-base420-1mp (from 50), 61 dB on the phone photo (from 29.5), 63 dB on the Sony (from 59)'.
- L47 [other] The Limits list leaves out that files with restart markers also fall back to CPU Huffman in batched GPU_HYBRID. That matters because the GPUJPEG section talks about adding markers to the library.
  - quote: `- Progressive files decode Huffman on the CPU. Lossless conversion to baseline, which we already have, avoids it.`
  - evidence: docs/reference/JPEG_DECODERS.md:57 ('not progressive or restart-marker files') and :469-470 ('nvJPEG's batched GPU_HYBRID decodes Huffman on the CPU again for files with markers (phone at batch 64: 32 ms of CPU, against 0.5 ms without)').
- L72 [status-stale] The colour stage has been added and measured: `jpeggpu-rgb` runs 1.6–5.4 ms, measured 2026-11-14, before this doc. RGB-comparable numbers therefore exist. Line 78 of this doc already says colour.cu does the stage, so the doc contradicts itself.
  - quote: `The harness numbers are planes-only, so they are not comparable with RGB decoders until the colour stage is added.`
  - evidence: docs/reference/JPEG_DECODERS.md:64 ('RGB with our colour stage (`jpeggpu-rgb`) 1.6–5.4 ms') and :249-267 (jpeggpu-rgb table: 5.39 / 1.63 / 1.56 ms). eval/jpeg-decoders/harness/dec_gpu.cpp:307 registers the 'jpeggpu-rgb' decoder (9942ff1b).
- L79 [wrong-behavior] Two parts are wrong. (1) The kernel also has an h1v2 (4:4:0) path, added in 94c4dec0. (2) Other sampling does not fail silently: the harness caller rejects anything other than 1x1, 2x1 and 2x2 with an error string, and that includes 1x2, so the new h1v2 path is not reachable from the harness.
  - quote: `It supports only 4:2:0, 4:2:2 and 4:4:4 and fails silently on other sampling.`
  - evidence: eval/jpeg-decoders/harness/colour.cu:27-31 has the h1v2 branch; `git show 94c4dec0 -- eval/jpeg-decoders/harness/colour.cu` adds it. eval/jpeg-decoders/harness/dec_gpu.cpp:82-84: `if (!((hs == 1 && vs == 1) || (hs == 2 && vs == 1) || (hs == 2 && vs == 2))) return "colour stage: sampling ... not supported";` (present since 9942ff1b).
- L88 [contradiction] The licence decision is the fourth bullet in 'Decisions this rests on'. Decision 3 is DCT scaling. The numbering was off by one from the first version (83fbd5cd).
  - quote: `**Licence.** GPL-3.0. Under decision 3 we can change the app's licence.`
  - evidence: Lines 11-17: 1 pixel_hash, 2 GPU import only / viewer, 3 DCT scaling, 4 'The licence can change if needed.', 5 effort.
- L118 [wrong-value] `docs/gpu.md` was never in this repository, so 'no longer in the repository' is wrong. The note is most likely parajpeg upstream's own docs/gpu.md; gpu_decoder.cu, cited just above, is also a parajpeg source file.
  - quote: `An earlier note (`docs/gpu.md`, which is no longer in the repository) said the CUDA backend had never run on hardware.`
  - evidence: `git log --all -- docs/gpu.md '**/gpu.md'` returns nothing, and `git log --all --diff-filter=D --name-only | grep gpu.md` is empty. The text was first written as 'Our docs (`docs/gpu.md`)' in 83fbd5cd and reworded in 94c4dec0.
- L126 [wrong-behavior] This is true of upstream parajpeg, but not of the build the app uses. The app pins darktorres/parajpeg 8e2c53a, whose shim serializes decodes, so concurrent callers wait rather than hang.
  - quote: `its thread pool has a single job slot and isn't safe for concurrent callers.`
  - evidence: Cargo.toml:43 `parajpeg = { git = "https://github.com/darktorres/parajpeg", rev = "8e2c53a89d6681615478dbd52d7efdb18f136c01" }` (since 9942ff1b, 2026-11-14). docs/reference/JPEG_DECODERS.md:241-244: 'The fork's shim serializes the decodes (`darktorres/parajpeg` `8e2c53a`, regression test `decodes_on_several_threads_at_once_all_finish`)... Upstream has the bug as well.'
- L133 [wrong-value] The pin moved before this text's record commit: commit 6a8ec301 (2026-11-23) moved fast_image_resize to the 6.2.0 port at 32516f40.
  - quote: `The app pins a   fork (`darktorres/fast_image_resize` at `0ea7089`), whose arithmetic I have not checked.`
  - evidence: Cargo.toml:166 and fuzz/Cargo.toml:87: rev = "32516f40454e1b227e24d7834cba5ca51076b921". `git log -S'32516f40...' -- Cargo.toml` shows 6a8ec301 'Pin fast_image_resize to the 6.2.0 port (the fork's photo-gallery-6.2.0 branch)'.
- L136 [status-stale] The batched encoder has been written as a standalone eval harness. It landed in the same commit as this doc, and line 5 of this doc already says so. It is not yet wired into the app.
  - quote: `nvJPEG's encoder is single-image, and no GPU encoder in our set is batched. We will write one (see   `GPU_BATCHED_ENCODER_PLAN.md`).`
  - evidence: eval/jpeg-encoder/{encode_gpu.cu,encode_gpu.h,test_encoder.cpp,build.ps1,README.md} (83fbd5cd, 2026-11-18). eval/jpeg-encoder/README.md: 'Status: standalone harness, not yet wired into the app. Phase 2 (optimized Huffman tables) is not implemented.'
- L157 [wrong-value] This verification refers to the fork named at line 133, whose pin is stale. The fork to check is now 32516f4 (the 6.2.0 port), not 0ea7089.
  - quote: `- The fork's MKS2021 arithmetic against upstream.`
  - evidence: Cargo.toml:166 rev 32516f40... (6a8ec301).
- L160 [status-stale] The repository already answers this. The app's parajpeg dependency is the fork at exactly 8e2c53a, and JPEG_DECODERS.md records that this commit's shim serializes decodes. The source is not vendored, but the app builds against it.
  - quote: `- Whether the viewer's parajpeg calls are serialized in the app (the serializing shim lives in the fork, commit   `8e2c53a`, and isn't in this checkout).`
  - evidence: Cargo.toml:41-43 pins darktorres/parajpeg rev 8e2c53a89d66... (9942ff1b, 2026-11-14). crates/codec/src/decode.rs:219-222 calls parajpeg::header/decode_rgb. docs/reference/JPEG_DECODERS.md:241-244 and eval/jpeg-decoders/README.md:14-16 confirm.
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

- L3 [stale-commit-or-date] The doc was edited after the commit the header names, so the header no longer vouches for the current content.
  - quote: `> Record: content as of commit `7bdfde57`, 2026-11-28.`
  - evidence: `git log -- docs/plans/DECODE_ONCE_PLAN.md`: 8da3ca44 (2026-12-02, "MFT plan: rewritten ...") changed line 41 (the NTFS plan reference). That is after 7bdfde57 and e8b2db6e (2026-11-28).
- L5 [wrong-value] `PdqIndex` appears nowhere in the doc except this banner. The banner also leaves out the larger unbuilt design that 3.6 onward describes, as if it existed.
  - quote: `Section 3.6 and everything after it name the `Pairer` and `PdqIndex`, which are`
  - evidence: `grep -c PdqIndex docs/plans/DECODE_ONCE_PLAN.md` = 1 (the banner). These are absent from the tree: `dups_state`, `crates/jobs/src/budget.rs` / `DecodeBudget` (`git ls-files crates/jobs/src` has no budget.rs), `FilePass::Duplicates` (notice.rs:508-516 has Thumbs, Borders, Import), the four-value duplicates facet (FilterBar.qml:75 has three choices) and `crates/import/src/duplicates.rs`.
- L10 [renamed-or-moved] The round is no longer `Inner::round` in runner.rs, and its passes and order differ. The sentence also describes the pre-plan decode path (an import that decodes DCT-scaled) in the present tense, but the import now reads headers only.
  - quote: `(`Inner::round` in `crates/library/src/runner.rs`: Crops, Scans, **Import**, **Borders**, **Thumbs**)`
  - evidence: crates/library/src/lane.rs:289 `Inner::round_with` (`round` is `#[cfg(test)]` at :285). The pass list at lane.rs:340-367 is Scans, Import, Thumbs, Placeholders, Hashes, Pairing, Borders. Crops run on the coordinator's crop thread (coordinator.rs:9). analyze.rs:186-206: `analyze_image` reads the header only (`self.decoder.dimensions`).
- L10 [renamed-or-moved] The file moved when the desktop app was split into area crates.
  - quote: `(`crates/desktop/cpp/providers.cpp`: 8 threads, no explicit priority)`
  - evidence: `git ls-files` lists crates/desktop-search/cpp/providers.cpp (split in 1aa9ab10, 2026-12-05). providers.cpp:161 still sets 8 threads for thumbnails.
- L10 [wrong-value] The R-86 row is at line 35, not 41.
  - quote: `Open item R-86 (`docs/plans/REVIEW.md:41`).`
  - evidence: `git grep -n R-86 docs/plans/REVIEW.md` returns line 35 (the table row).
- L16 [stale-commit-or-date] The dated re-check no longer holds. Several listed homes have moved or no longer exist.
  - quote: `Homes after Modularity (re-checked 2026-11-10 at `d2cbc13`)`
  - evidence: `Catalog::prepare` is in crates/catalog/src/open.rs:53, not core.rs. `pdq_hashes` and `store_pdq_pair` have no matches in crates/. There is no `fn expected` in the catalog's schema.rs (it has `expected_for` at :317 and `current_expected` at :326). rebuild.rs has `carry_rows_oracle` (:2186), not `carry_rows`. The thumbcache has no `pending_sql`. `CACHE_VERSION` is in crates/model/src/versions.rs:54, not thumbcache config.rs.
- L17 [wrong-value] The check is no longer at line 107. The platform-cfg rule also has listed exceptions now.
  - quote: `A dependency must point to a line *earlier* in the file (`tools/boundaries.py:107`).`
  - evidence: tools/boundaries.py:187 emits "which is not on an earlier line". Rule 4 (boundaries.py:16-19) allows the `PLATFORM_GLUE` files outside pg-platform.
- L20 [wrong-value] The test recipe has moved and gained a feature flag.
  - quote: ``justfile:70` runs `cargo test --workspace --locked``
  - evidence: justfile:87: `cargo test --workspace --locked --features pg-driver/fault {{ args }}`.
- L23 [missing-path] MODULARITY_REVIEW_4.md was deleted, so it says nothing now.
  - quote: `though `MODULARITY_REVIEW_4.md:3` still says "all open"`
  - evidence: `git log --diff-filter=D -- '*MODULARITY_REVIEW_4.md'`: 56bd08c3 (2026-11-12). `git ls-files` has no such file.
- L24 [wrong-value] The 100 ms writer wait is defined at another line. The value is unchanged.
  - quote: `(`crates/app/src/inbox.rs:73`)`
  - evidence: crates/app/src/inbox.rs:130 `pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_millis(100);`
- L28 [contradiction] The rule now excepts the catalog's schema: each layout change is a migration, one version each, before the first release too. The schema is at version 4.
  - quote: `the rule stays, and covers everything versioned (every constant in `crates/model/src/versions.rs`, the catalog's schema, the bench layouts' names, any format number): nothing is bumped before the first release.`
  - evidence: crates/model/src/versions.rs:5 says "nothing versioned is bumped, but the catalog's schema", and :12-14 "The catalog's schema is the exception ... each change to its layout is a migration". versions.rs: `CATALOG_SCHEMA_VERSION: i64 = 4`. schema.rs:95-102 lists migrations v2-v4 (added 2d4cdcc0 2026-12-08, 34674adb and 1f962907 2026-12-09).
- L30 [wrong-value] The module doc that states the rule now runs to line 19.
  - quote: `replace the rule with a pointer to the module doc of `crates/model/src/versions.rs` (lines 1-9)`
  - evidence: crates/model/src/versions.rs:1-19 is the `//!` module doc.
- L32 [renamed-or-moved] IMPORT_VERSION, like CACHE_VERSION on the next line, no longer lives in its owner crate.
  - quote: `the `IMPORT_VERSION` doc in `crates/analysis/src/analyze.rs` (the constant is at `:27`);`
  - evidence: crates/model/src/versions.rs:25 `pub const IMPORT_VERSION` and :54 `pub const CACHE_VERSION`. tools/test_versions.py fails on a `*VERSION` constant outside that module.
- L39 [stale-commit-or-date] REVIEW.md no longer has an R-123 row.
  - quote: ``docs/plans/REVIEW.md` R-123 (line 85; the catalog split, not the version rule)`
  - evidence: `grep -n R-123 docs/plans/REVIEW.md` finds nothing.
- L41 [status-stale] Neither item is open. L-59 was removed as obsolete, and L-24 is no longer in the ledger. The REFACTOR_MEASUREMENTS S-13.5 heading is at line 112, not 111.
  - quote: `Close ledger items L-24 and L-59 in `docs/plans/REVIEW_LEDGER.md` (both Open;`
  - evidence: docs/plans/REVIEW_LEDGER.md:22 "Removed in this pass: L-08 and L-09 (done), L-59 and L-88 (obsolete)". `grep L-24` finds no match. docs/reference/REFACTOR_MEASUREMENTS.md:112 "## Refactor S-13.5 ...".
- L41 [broken-link] The `content_gen` bullet on the cache's `Source` is in section 6, "Content generation", not under Catalog (section 5).
  - quote: ``docs/plans/NTFS_MFT_SCAN_PLAN.md` (Catalog, the `content_gen` bullet on the thumbnail cache's `Source`)`
  - evidence: docs/plans/NTFS_MFT_SCAN_PLAN.md:1024 is "### 6. Content generation", and :1037 is the bullet "The thumbnail cache's `Source` becomes `(mtime, turns, content_gen)`".
- L43 [wrong-value] The sentence has moved.
  - quote: `"baseline is frozen" (line 253; a migration policy, not a version rule)`
  - evidence: crates/README.md:327 "The baseline is frozen: every change to the layout is a migration".
- L51 [missing-symbol] `Hashing` was removed when the import stopped decoding. The import takes nothing from `Features`.
  - quote: `the import takes `Hashing` (`Compute` or `Skip`) from it.`
  - evidence: `git log -S "enum Hashing"` shows it added in aeb7d2cb and removed in 5fcff8bb (2026-11-17), and `git grep Hashing::` has no matches. passes.rs:386 calls `pg_import::import_at(..., &|| true, ...)`.
- L82 [wrong-behavior] Only the Hashes and Borders passes read the FeatureCell after each batch, and Pairing checks it at its start. The import's closure is constant, and the Thumbs pass's closure watches the height and the cache setting.
  - quote: `Each pass takes a `still_wanted` closure (`import_while`, `run_while`, `find_while`, `hashes::hash`) that reads the cell after each batch.`
  - evidence: passes.rs:386 `import_at(..., &|| true, ...)`. passes.rs:551 thumbs `&|| heights.get() == Some(height) && !thumbs.suspended()`. passes.rs:420 hashes `&|| features.get().duplicates`. passes.rs:506 borders `&|| features.get().borders`. passes.rs:445 pairing checks at start.
- L84 [renamed-or-moved] Both cells moved to shared.rs. The wiring named at line 99 (`Library::start` in runner.rs) and line 288 (`HeightCell::set` in runner.rs) moved too.
  - quote: ``FeatureCell` lives in `pg_library` (`crates/library/src/runner.rs`), beside `HeightCell` (`:48-80`).`
  - evidence: crates/library/src/shared.rs:35 `pub struct HeightCell` and :41 `pub struct FeatureCell`. The job start is `Runner::start` at crates/library/src/runner.rs:108, taking `features: FeatureCell`. `Inner` is at crates/library/src/inner.rs:43.
- L105 [status-stale] The panel now has a third background toggle, the thumbnail cache (`thumb_cache` pref). It suspends the Thumbs and Placeholders passes. The panel file has moved, and its fixed height is 540, not 560.
  - quote: `the prefs are `detect_borders` and `detect_duplicates`, and the panel has those two checkboxes.`
  - evidence: crates/app/src/prefs.rs:56 `pub thumb_cache: bool` (d4891079, 2026-11-18). crates/desktop-shared/qml/LibraryPanel.qml:182-188 has the `ui-thumb-cache` CheckBox, and :49 `height: 540`. passes.rs:531 and :613 skip Thumbs and Placeholders while `thumbs.suspended()`. LibraryPanel moved in 1aa9ab10 (2026-12-05).
- L148 [status-stale] The gate is no longer borders-only. The duplicates combo is refused while duplicate detection is off, and it has its own popup string. The start code also moved crates.
  - quote: `for §2.4 to 2.7 the gate is borders-only.`
  - evidence: crates/desktop-search/qml/FilterBar.qml:45-48 and :405-410 (`duplicatesBlocked`). crates/desktop/qml/Main.qml:654 `onDuplicatesBlocked: featurePopup.show(words.text("ui-duplicates-disabled"))`. ui.ftl:100. Added in 76fb1c43 (2026-11-27). `start_state` and `start_refused` are at crates/desktop-shared/src/controller.rs:109 and :151.
- L221 [wrong-behavior] The Import ledger also has Retry now.
  - quote: `Only the Thumbs ledger has a Retry action (`notice.rs:1163`)`
  - evidence: crates/model/src/notice.rs:1917-1920: `LedgerKind::File(FilePass::Import)` => `[Retry, ShowFailedFiles, CopyDetails]`; `FilePass::Thumbs` => `[Retry, CopyDetails]`.
- L256 [status-stale] Section 2.8 was never built and has no Superseded note, unlike the sections around it. Its premises have also changed: `borders_due` is a column of `files`, not `analysis`; `ledger::Counts` is now `pg_model::inbox::InboxCounts`; app/src/reexport.rs is gone; the borders checkbox shows no count.
  - quote: ``FeatureCounts` (new, in `pg-catalog` beside `status()`, `lookup.rs:174`).`
  - evidence: `git grep FeatureCounts\|CountsCell\|feature_counts\|bordersUnchecked` has no matches in crates/. baseline.sql:378 has `borders_due` in `files`, and the index is `files_borders_due` (:509). crates/catalog/src/ledger.rs:100 `use pg_model::inbox::InboxCounts as Counts`. ui.ftl:93 `ui-detect-borders = Detect borders in the background` (no count).
- L284 [wrong-value] The round order in this note is stale. A lane's round has no Crops or Cuts (they run on the coordinator's crop thread), and it has a Placeholders pass after Thumbs.
  - quote: `the round is `Crops, Cuts, Scans, Import, Thumbs, Hashes, Pairing, Borders`.`
  - evidence: crates/library/src/lane.rs:340-367 pushes Scans, Import, Thumbs, Placeholders, Hashes, Pairing, Borders. coordinator.rs:9 "The crop thread saves cropped copies and cuts borders". The lanes came in with 79e3010f (2026-11-18).
- L308 [status-stale] Section 2.10 was never built and has no status note. `Priority` has only `Normal` and `BelowNormal`, and there is no GUI- or render-thread raise. `gpu_device.cpp` also moved.
  - quote: ``Priority::AboveNormal` is added to `pg_platform::priority::Priority` (`crates/platform/src/priority.rs:6-10`; then `Normal`, `BelowNormal`, `Idle`).`
  - evidence: crates/platform/src/priority.rs:8-13 (Normal, BelowNormal). `git log -S AboveNormal -- crates` and `git log -S raise_render_threads -- crates` find nothing, so it was never built. The file is now crates/desktop-media/cpp/gpu_device.cpp.
- L341 [renamed-or-moved] The locale moved to the wording crate. Of the ten keys listed, only `ui-borders-disabled` and `ui-nothing-to-crop` exist, and with different wording. The shipped keys are `ui-detect-borders`, `ui-detect-duplicates`, `ui-duplicates-disabled` and `ui-options-borders-disabled`.
  - quote: `New keys in `crates/client/locales/en/ui.ftl`:`
  - evidence: crates/wording/locales/en/ui.ftl, moved from crates/client in 8e96dbd4 (2026-11-23). ui.ftl:99 "Border detection is off. Turn it on in the Library panel." and :103 "No file in the list has borders to crop.". `git grep` finds no ui-thumbnails-disabled, ui-no-border-here, ui-borders-not-checked, ui-start-option-disabled, ui-feature-*, ui-detect-borders-count or ui-pregenerate-thumbnails.
- L356 [renamed-or-moved] The words module moved to the wording crate. The crop button's phrase is now `ui-save-crops`, at another line of a moved FilterBar.qml.
  - quote: `The id test in `client/src/text/words.rs` covers each id.`
  - evidence: `git ls-files` lists crates/wording/src/words.rs and has no client/src/text/words.rs. crates/desktop-search/qml/FilterBar.qml:472 `words.phrase("ui-save-crops", 0, ...)`.
- L360 [renamed-or-moved] The Shell stub moved into an `app/` subfolder. The Settings stub still has only `realSize`.
  - quote: ``stubs/pg/gallery/Shell.qml` (`:8`, which has `viewerStep`)`
  - evidence: crates/desktop/tests/qml/stubs/pg/gallery/app/Shell.qml:14 `function viewerStep`. stubs/pg/gallery/Settings.qml contains only `property bool realSize: false`.
- L371 [status-stale] The guard was not removed. Viewer N still needs a file with borders, the test still expects None for a plain still, and the N button is still hidden without borders.
  - quote: `The viewer N guard is removed (`keys.rs:138`, decided 2026-11-13).`
  - evidence: crates/client/src/keys.rs:261 `Key::Letter('N') if shown.has_borders && mods.plain() => Viewer::MarkBorder`. keys.rs:592 `assert_eq!(viewer(Key::Letter('N'), NONE, STILL), None)`. crates/desktop-shared/qml/RatingBar.qml:127 `visible: bar.hasBorders`.
- L375 [contradiction] 3.1 defines the hashes on the full stored decode F. The Hashes pass decodes DCT-scaled to at least 512x320 and hashes the pixels at that scale. ThumbHash comes from the cached thumbnail or a decode of at least 200 px. Line 22's own note agrees with the code, not with this sentence.
  - quote: `The definitions in 3.1 are unchanged;`
  - evidence: crates/analysis/src/analyze.rs:217 `MinSize::Sides(DECODE_MIN_LONG, DECODE_MIN_SHORT)` (512, 320; model/src/analysis.rs:169-171). analyze.rs:326-330: pixel_hash is the "Hash of the upright pixels at the decode scale". crates/render/src/maker.rs:117 `PLACEHOLDER_DECODE_SIDE: usize = 200`.
- L377 [missing-symbol] There is no migration 15. `hashes_owed` and `pairs_owed` are tables of the frozen baseline.
  - quote: `(migration 15, `TO_15_HASHES_OWED`)`
  - evidence: crates/catalog/src/baseline.sql:221 `CREATE TABLE pairs_owed(` and :225 `CREATE TABLE hashes_owed(`. schema.rs:95-102 MIGRATIONS = v2, v3, v4. `git grep TO_15` has no matches.
- L399 [wrong-behavior] decode_jpeg now checks the cap before it allocates and returns an error. Every decoder that sizes its own buffer goes through the same cap, so not only PNG and TIFF enforce it. The cap function is at limits.rs:10.
  - quote: ``decode_jpeg` (`codec/src/decode.rs:141-150`) has no check, so an over-cap JPEG decodes in full today.`
  - evidence: crates/codec/src/decode.rs:214 `fn decode_jpeg`, which calls `decoded_size("the JPEG", ...)` before both `resize` calls (added in 94c4dec0, 2026-11-26). codecs/limits.rs:10 `max_decode_bytes` and :16 `decoded_size`. gif.rs, jpeg.rs, tiff.rs and webp.rs import `limits::reserve`.
- L409 [wrong-value] The schema is at version 4 with three migrations, kept as SQL files. The next migration would be v5.
  - quote: `The current build's schema is version 1 with no migrations (`MIGRATIONS` is empty; see `crates/catalog/src/schema.rs`), so the next migration is `TO_2` (1 to 2)`
  - evidence: crates/catalog/src/schema.rs:95-102 lists `migrations/v2_placeholder_marks.sql`, `v3_deferred_ddl.sql` and `v4_link_triggers_unsorted.sql`. crates/model/src/versions.rs `CATALOG_SCHEMA_VERSION: i64 = 4`.
- L441 [wrong-value] The test has moved, and `expected()` is now `expected_for` / `current_expected`.
  - quote: ``expected_schemas_follow_the_version` (`schema.rs:851-865`)`
  - evidence: crates/catalog/src/schema.rs:606 `fn expected_schemas_follow_the_version`. schema.rs:317 `expected_for` and :326 `current_expected`.
- L447 [missing-symbol] No `DUPS_VERSION` or `set_dups_version` exists, and none ever did. The pairs are versioned by `PAIRING_VERSION`, and the hash definition is covered by `IMPORT_VERSION`.
  - quote: `so `DUPS_VERSION` is registered there at 1 and `set_dups_version` re-arms nothing on a catalog of today's definition.`
  - evidence: `git log -S DUPS_VERSION -- crates` is empty. crates/model/src/versions.rs has `PAIRING_VERSION: i64 = 1`, and IMPORT_VERSION's doc covers "the pixel or file hash ... the PDQ hash". crates/catalog/src/lifecycle.rs:498 `set_pairing_version`. types.rs:319-328 `Versions { import, borders, thumbs, pairing }`.
- L466 [wrong-value] `analysis.format` and `analysis.kind` are integer codes now, so the bump's `kind = 'image' AND format = 'jpeg'` would match nothing. `analysis` also no longer has the `pdq`, `thumbhash` or `borders_due` columns that 3.3 to 3.5 write.
  - quote: ``format = 'jpeg'` is verified: `Format::Jpeg` serialises as `jpeg``
  - evidence: crates/catalog/src/baseline.sql:26 `kind INTEGER NOT NULL -- files.kind ... (media::Kind::code)` and :32 `format INTEGER -- an image's format::Format::code`. The `analysis` columns (baseline.sql:20-60) have no `pdq`, `thumbhash` or `borders_due`.
- L467 [renamed-or-moved] The busy timeout is now a constant of pg-dbfile that the catalog applies. The value is unchanged.
  - quote: ``busy_timeout` (5000 ms, `schema.rs:377-378`)`
  - evidence: crates/dbfile/src/lock.rs:14 `pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);`. crates/catalog/src/schema.rs:157 `conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?`.
- L531 [status-stale] This change has already landed: store_borders returns `Result<bool>`.
  - quote: `` `store_borders` returns `Result<bool>` instead of `Result<()>` (`writers.rs:419-422`). ``
  - evidence: crates/catalog/src/writers.rs:1437-1442 `pub fn store_borders(&mut self, item, size, borders) -> Result<bool>`, documented "Returns whether the borders were stored".
- L544 [missing-symbol] The names were not adopted. The passes are `PassPhase::Hashes` and `PassPhase::Pairing`, the words are `msg-pass-hashes` and `msg-pass-pairing`, and there is no `FilePass::Duplicates`. The `file_failures.pass` comment the bullet calls stale is now in baseline.sql and reads `FilePass::key`.
  - quote: ``Phase::Duplicates` in `model/src/progress.rs`, the words `pass-duplicates` in `text.ftl``
  - evidence: crates/wording/src/lib.rs:311-312 (`PassPhase::Hashes`, `PassPhase::Pairing`; `Message::PassHashes`, `Message::PassPairing`). crates/wording/locales/en/text.ftl:69-70. crates/model/src/notice.rs:508-516 (FilePass: Thumbs, Borders, Import). crates/catalog/src/baseline.sql:146 `pass TEXT NOT NULL, -- FilePass::key`.
- L545 [wrong-value] This is the same stale round order as line 284. The lane round now has Placeholders, and Crops and Cuts are not in it.
  - quote: `Superseded 2026-11-16 (commit aeb7d2c): the order is `Crops, Cuts, Scans, Import, Thumbs, Hashes, Pairing, Borders`;`
  - evidence: crates/library/src/lane.rs:340-367 runs Scans, Import, Thumbs, Placeholders, Hashes, Pairing, Borders. coordinator.rs:9 (crop thread).
- L563 [missing-symbol] The `--retry-errors` flag no longer exists. The CLI was replaced by the headless driver, and the `retry_errors` parameter was removed in STORAGE_AND_CLEANUPS B3, which made Retry work for imports.
  - quote: `(`--retry-errors` or a change of the file clears it)`
  - evidence: `git grep -n "retry-errors\|retry_errors" -- crates` has no matches. docs/plans/STORAGE_AND_CLEANUPS_PLAN.md:93 and :11 (B3 implemented).
- L631 [wrong-behavior] Import has Retry too. The QML no longer compares a bare `selectedPass === 3`: it uses a named `scanFoldersCode: 3`, which a Rust test pins.
  - quote: `The Retry action is on the Thumbs ledger only (`notice.rs:1163`).`
  - evidence: crates/model/src/notice.rs:1917-1920 (Import and Thumbs both have `Action::Retry`). crates/desktop-shared/qml/InboxPanel.qml:51-54 `readonly property int scanFoldersCode: 3` ("which the ledgers' test pins to this value") and :393. `kind_code` is at crates/desktop-core/src/ledgers.rs:11, and `LedgerKind::ALL` at notice.rs:553.
- L635 [missing-symbol] `BUSY_RETRY` no longer exists. The job's wait loop is now in pg-jobs' service and the coordinator, not runner.rs.
  - quote: `The job waits with `waker.wait(None)` (`runner.rs:359-361`), and only the busy retry (`BUSY_RETRY`, 5 s, while a lease is held) times the wait.`
  - evidence: `git grep BUSY_RETRY -- crates` has no matches. `waker.wait(None)` is at crates/jobs/src/service.rs:286 and :328, and at crates/library/src/coordinator.rs:1919.

**Owner decisions:**

- {"line":207,"question":"Are the not-built parts of the 2026-11-13 decision still wanted: the `ui-no-border-here` and `ui-borders-not-checked` popups and the grid's `Borders::Pending` state? Or are they dropped, so the doc should say so?","context":"Only `ui-nothing-to-crop` exists (ui.ftl:103). `git grep` finds neither string and no `Pending` variant. `borders_due` now lives on `files` (baseline.sql:378), so the planned `a.borders_due` column 16 no longer applies. The 2.4-2.7 note lists the built strings without saying the others were dropped."}
- {"line":256,"question":"Is section 2.8 (feature counts in the Library panel's checkboxes, the CountsCell and Change::Counts) dropped, or still planned?","context":"Nothing of 2.8 exists, and the shipped labels have no count (`ui-detect-borders = Detect borders in the background`). The Phase 3 counts in 3.9 and 3.10 build on it. The wording of the status note depends on this choice."}
- {"line":304,"question":"Is 2.10 (GUI thread and render thread at AboveNormal) dropped, or still planned?","context":"`Priority` is now Normal and BelowNormal only (priority.rs:8-13), after STORAGE_AND_CLEANUPS B3 removed Idle. `AboveNormal` and `raise_render_threads` were never added. The section is written as if it will happen."}
- {"line":371,"question":"Should the viewer N guard still be removed, as decided on 2026-11-13, so that N and its button work on any still?","context":"keys.rs:261 still requires `shown.has_borders`, the test at keys.rs:592 expects None, and RatingBar.qml:127 still has `visible: bar.hasBorders`. The doc says the guard \"is removed\"."}
- {"line":1,"question":"Should this plan get a Status table (or an explicit 'abandoned/superseded' status) per phase, or does it stay a pure record?","context":"The inline notes show Phase 2 built in part and Phase 3 replaced by the Hashes and Pairing passes. Parts of Phase 4 exist (`files_log` and `meta.log_horizon` in baseline.sql:1185, `prune_log` in lifecycle.rs). The Phase 5 single-decode merge has not landed (separate Thumbs, Placeholders, Hashes and Borders decodes). Nothing in lines 1-651 says which phases are done, dropped or open."}

## DECODE_ONCE_PLAN.md 652-1313

agent aa0921440b2bc0f4b

**Summary:** Lines 652-1313 are badly out of date. Much of Phase 4 has since landed in a different form: files_log keyed by link and carried across rebuilds, the log_horizon prune, and the hash_runs mate stamps. The files/links split, the paged Upgrade, the desktop crate split, the CLI's removal, the pg-perf removal and the move to uv invalidate many "today" claims, paths and symbols. Several Phase 6 steps also still depend on the superseded 3.4 version bump.

- L656 [wrong-behavior] remove_root no longer marks files missing. It deletes the folder's files for good through the removal machinery. The scan's removals also delete `links` rows now, not only `files` rows, and the `rebind`/`replace` cites have moved.
  - quote: ``remove_root` sets `files.missing = 1` instead (`catalog/src/roots.rs:58-70`), which *is* stamped (`files_source_changed`)`
  - evidence: crates/catalog/src/roots.rs:216-234 (remove_root: begin_removal, hide_pages, drive_removal; doc: "its files out of the catalog for good"); crates/catalog/src/removal.rs:133 deletes files; pair.rs rebind at :982 (DELETE FROM files at :1022), replace at :1124
- L660 [missing-symbol] TO_2_CHANGE_STAMPS no longer exists. The stamps are triggers in baseline.sql. `files.rotation` is now `files.turns`, and `kind` is stamped by a separate trigger.
  - quote: ``files.changed` is stamped by `TO_2_CHANGE_STAMPS` (`schema.rs:55-66`) for size, mtime, rotation, kind and missing, and by its `analysis_cut_stamp` for the cut columns`
  - evidence: git grep TO_2_CHANGE_STAMPS: no match. baseline.sql:838 files_source_changed (mtime, turns, missing, size, content_gen); :744 files_listing_changed (created, kind); :736 analysis_listing_changed; :726 analysis_cut_stamp (cuts, width, height); :753 links_listing_changed
- L664 [contradiction] The `files_changed` index does not exist. CATALOG_SIZE_PLAN D2 dropped it, as this doc's own 4.6 step 2 (line 858) says. The cites for `next_seq!`/`seq!` have also moved.
  - quote: `indexed by `files_changed` (`schema.rs:543`)`
  - evidence: baseline.sql indexes: files_seq (:500) and no files_changed; docs/plans/CATALOG_SIZE_PLAN.md:192 "D2. Drop the files_changed index"; sql.rs: next_seq! at :18, seq! at :24
- L672 [status-stale] `files_log` already exists in baseline.sql (RV-0529) with a different shape: link ids and a kind. Removals and renames are logged by link triggers, not by the planned `files_removed`/`files_renamed` triggers on `files`. 4.3 still presents the table as new in TO_11.
  - quote: `CREATE TABLE files_log (seq INTEGER PRIMARY KEY, id INTEGER NOT NULL);`
  - evidence: baseline.sql:410-414 CREATE TABLE files_log(seq INTEGER PRIMARY KEY, link_id INTEGER NOT NULL, kind TEXT CHECK (kind IN ('removed','renamed'))); :765 links_removed_log; :753-762 links_listing_changed logs renames; commits e8b2db6e (2026-11-28), ae11be8c (2026-12-03)
- L680 [renamed-or-moved] The TO_11 SQL sketches name columns the current schema no longer has. `files` has no folder_id, name, ext or order_key (they moved to `links`; order_key was removed). `analysis` has no pdq, thumbhash, borders_due or dups_state (borders_due is on `files`; ThumbHash is `placeholders.hash`).
  - quote: `CREATE TRIGGER files_renamed AFTER UPDATE OF folder_id, name, ext, created, order_key ON files`
  - evidence: baseline.sql:356-381 files columns; :391-404 links(folder_id, mid, name, ext, ...); :20-61 analysis columns (no pdq/thumbhash/borders_due); :229-236 placeholders(hash); order_key removed in d7c09621
- L728 [contradiction] `files_log` is in CARRIED, and the rebuild keeps link ids and change numbers so the carried log stays meaningful. There are now three lists (CARRIED, NOT_CARRIED, TRANSIENT), and the cites have moved.
  - quote: `It goes in `TRANSIENT`: a rebuild sets `log_horizon` to the current change number, so no carried log row could ever be read (4.5).`
  - evidence: crates/catalog/src/rebuild.rs:971-973 ("files_log" in CARRIED: "the rebuild keeps the link ids and the change number, so the log it carries means the same thing"); TRANSIENT :1012 = [scan_leases, deferred_ddl]; NOT_CARRIED :1019; test schema.rs:429
- L669 [renamed-or-moved] Migrations are no longer TO_N consts. Each is a SQL file under `migrations/` named for the version it makes. v2 to v4 exist, so the next migration is v5. The SEEDS and expected() cites have also moved.
  - quote: ``TO_11` is one const after `TO_10`, with one `MIGRATIONS` entry.`
  - evidence: crates/catalog/src/schema.rs:95-102 MIGRATIONS (v2_placeholder_marks.sql, v3_deferred_ddl.sql, v4_link_triggers_unsorted.sql); CATALOG_SCHEMA_VERSION = 4 (crates/model/src/versions.rs:62); SEEDS at schema.rs:130; expected_for at :317
- L736 [missing-symbol] No `present_analysis!` macro exists. Duplicate membership is now read from `hash_runs` (the `hash_run!` and `duplicates!` macros).
  - quote: `the same rule as `present_analysis!` (`query/src/lib.rs:65-69`)`
  - evidence: git grep present_analysis: no match; crates/query/src/lib.rs:425-451 hash_run!/duplicates! read hash_runs
- L829 [status-stale] D27 is built. `hash_runs` and its status triggers already stamp the hash mates at the 1<->2 crossings, so the six file_hash/pixel_hash probe triggers of 4.4 are not needed. The pair stamps wait on `pdq_near` (5.0).
  - quote: `At a billion files, `BOUNDED_MEMORY_PLAN.md` D27's `hash_runs` with `present_xor` replaces the probes, with the same rule: stamp on a 1 to 2 transition.`
  - evidence: baseline.sql:421-428 hash_runs; :892-1000 upkeep triggers; :1212-1225 hash_runs_status_up/down stamp files.changed; :1211 "The pairs (PDQ) are not stamped here: their stamps come with pdq_near (5.0)"; BOUNDED_MEMORY_PLAN.md:114 "2.1.5 hash_runs and its triggers | Built"; commit 8689275a
- L828 [contradiction] The bullet calls the cascade question unsettled and says the design does not rely on it, then says the cascade does fire the triggers (also line 954, settled 2026-11-13). The built triggers rely on the cascade firing.
  - quote: `is **not settled** by the source (the foreign-key action trigger, `sqlite3.c:139058`, was not enough). The design does not rely on it.`
  - evidence: baseline.sql:764 links_removed_log ("its own, or its file's, through the cascade"); :929-930 hash_runs_analysis_deleted skips the cascade case; doc line 954 "Settled 2026-11-13"
- L833 [wrong-behavior] `set_mark` now treats a missing key as another value and sets it. It and the version setters (`set_import_version`, `set_borders_version`, `set_thumbs_version`, `set_taken_zone`) are `#[cfg(test)]`. Production recomputes run as the paged Upgrade's steps (`upgrade.rs`). `set_dups_version` does not exist (PAIRING_VERSION is the duplicates mark).
  - quote: ``set_mark` errors on a missing key (`lifecycle.rs:98-112`), which is why TO_11 seeds it. `set_thumbs_version` (`lifecycle.rs:151`)`
  - evidence: crates/catalog/src/lifecycle.rs:197-210 (#[cfg(test)] fn set_mark; "A mark that is not there … is set"); :180, :480, :523, :536 all #[cfg(test)]; crates/catalog/src/upgrade.rs:1-8; crates/model/src/versions.rs:34 PAIRING_VERSION
- L834 [wrong-behavior] No `copy_tables` exists; the rebuild copies the CARRIED tables in batches. It does not reset `log_horizon`: it carries `files_log` and keeps the change numbers.
  - quote: `A rebuild sets it to the current `meta.seq`, so every client cursor is below it and gets `Reload`. `copy_tables` (`rebuild.rs:181-221`) copies meta's keys from the old file (`rebuild.rs:204-211`)`
  - evidence: git grep 'fn copy_tables': only test copy_tables_oracle (rebuild.rs:2200); rebuild.rs:1417-1480 copies CARRIED in batches; no log_horizon in rebuild.rs; rebuild.rs:971-973
- L841 [status-stale] Pruning is built, but differently. It is `Catalog::prune_files_log` in lifecycle.rs, and there is no log.rs or CLI. `LOG_KEEP` is the 1,000,000 threshold and `LOG_PRUNED_TO` is 512,000. Pages are `SWEEP_BATCH` (1000). The log is never counted whole (D-9): two seeks from the newest end decide. Each page moves the horizon to the newest seq it deleted.
  - quote: `**Pruning** runs at the end of each Scans pass and each CLI scan (`crates/catalog/src/log.rs`, new module). The constants: `LOG_PRUNE_ABOVE` = 1,000,000, `LOG_KEEP` = 512,000, `LOG_PRUNE_PAGE` = 10,000`
  - evidence: crates/catalog/src/lifecycle.rs:546-634 (LOG_KEEP = 1_000_000, LOG_PRUNED_TO = 512_000, prune_log); types.rs:144 SWEEP_BATCH = 1000; crates/library/src/passes.rs:219 calls prune_files_log after a complete walk; commit 8689275a; crates/catalog/src/log.rs absent
- L860 [wrong-value] Every catalog connection now sets `temp_store = FILE` (BOUNDED_MEMORY_PLAN D2), so `temp.delta_ids` lives on disk.
  - quote: `(`temp_store = MEMORY` is already set, `schema.rs:377-378`)`
  - evidence: crates/catalog/src/schema.rs:146-152 SETTINGS: "PRAGMA temp_store = FILE"; commit 8689275a
- L865 [wrong-value] The rusqlite fork is pinned at rev 6f5c6dab now. SQLite is still 3.54.1 and the versions are still 0.43.0/0.40.0. Line 954 cites the same old rev.
  - quote: `rusqlite 0.43.0 at the fork rev `ac441bb``
  - evidence: Cargo.toml:175 rusqlite rev = 6f5c6dabe091ff96a521670f0f831ee8689743ba; Cargo.lock:1297-1299, :2560-2562; vendor/README.md:106 (SQLite 3.54.1); rev changed in 5b97f85e
- L869 [wrong-value] `key_sql`'s Extension key is now `pg_ext(l.ext)`, the extension's name from the link's code. The list leaves out the Verdict key (`v.verdict`). The cites for compare_keys and key_sql have moved.
  - quote: `Text for Extension (`NULLIF(f.ext, '')`), and integers for the rest (Size, Modified, Taken, Created, Rating, Megapixels, Width, Height, the AspectRatio and Borders values in millionths, Duration, Frames)`
  - evidence: crates/query/src/lib.rs:475-514 (Extension => pg_ext(l.ext); Verdict => v.verdict); compare_keys at catalog/src/browse/read/grid.rs:138-149
- L888 [renamed-or-moved] `order_key` was removed (d7c09621). `grid_sql` orders by the merged folder's key, the name key and the link id, with `{dir}` on all three. 4.7's `Placed.order`, its 'beside `order_key`, rules.rs:257' home and SORT_COLUMN 'at grid.rs:35' all name the old layout.
  - quote: `but Name descending reverses `order_key` and `id` (`dir` at `grid.rs:160`, `ORDER BY f.order_key {dir}, f.id {dir}` at `:166`)`
  - evidence: crates/catalog/src/browse/read/grid.rs:269-279 (ORDER BY mf.key {dir}, path_name_key(l.name) {dir}, l.id {dir}); SORT_COLUMN = 23 at :36; git grep order_key in crates/model/src: none; crates/model/src/rules.rs:287 name_key
- L890 [wrong-value] `Entry` is 80 bytes now, and a const assert pins it. The byte figures for Option A, `Placed` and the 6 MB / 32 MB estimates are based on 56.
  - quote: `**Option B: the sort position is carried beside each entry; `Entry` stays 56 bytes.**`
  - evidence: crates/model/src/grid.rs:1 ("Entry, 80 bytes"), :76 `assert!(size_of::<Entry>() == 80)`
- L902 [wrong-behavior] Grid entries are per link now. `Entry.link` is a `LinkId`, `position_of` takes a `LinkId`, and `files_log` logs link ids. A file with two present links has two entries, so an index and removals keyed by `FileId` cannot identify a row. The Grid cites have moved as well.
  - quote: `It gains an id index, `HashMap<FileId, usize>`, and it stores the stamp it last applied. `position_of` (`grid.rs:168`) becomes an index lookup.`
  - evidence: crates/client/src/grid.rs:272 pub fn position_of(&self, link: LinkId); Grid at :187; arrive at :437 (held at :442); selection_after at :659; Plan::shape at :73; crates/catalog/src/browse/read/grid.rs:22 ("a file at each of its present links"); baseline.sql:410 files_log.link_id
- L926 [renamed-or-moved] The desktop app was split into area crates, and the gallery model moved.
  - quote: `The gallery model's `show()` (`crates/desktop/src/gallery/model.rs`, about lines 215–258)`
  - evidence: crates/desktop-gallery/src/gallery/model.rs:315-345 (show, begin_insert_rows, begin_remove_rows, data_changed); split in 1aa9ab10 (2026-12-05)
- L936 [renamed-or-moved] `Change` lives in `pg_model::job` now, and the desktop library and pump files moved to area crates. `Imported` is still sent at pass end (passes.rs:386-389), so line 940's runner.rs:520-525 cite has moved too.
  - quote: ``Change` (`jobs/src/events.rs:128`) stays payload-free and `Copy`. `Imported` and `Scanned` are sent as today, and the desktop pump coalesces them per pass (`desktop/src/library.rs:41`, `pump.rs:33-62`).`
  - evidence: crates/model/src/job.rs:9-23 (#[derive(Clone, Copy…)] pub enum Change); crates/desktop-library/src/library.rs:73; crates/desktop-core/src/pump.rs; crates/library/src/passes.rs:386-389, shared.rs:402-405
- L937 [wrong-behavior] Main.qml has no `reloadAll`/`refreshGrid` functions. The handlers call Rust invokables: `onScanned: shell.reloadAll()` and `onImported: shell.reloadList()`.
  - quote: `Today `Main.qml` calls `reloadAll()` on `onScanned` (`:127`) and `refreshGrid()` on `onImported` (`:128`); `reloadAll` (`:255`) calls `refreshGrid` (`:257`).`
  - evidence: crates/desktop/qml/Main.qml:180-181; git grep 'function reloadAll\|function refreshGrid' in qml: none
- L944 [wrong-value] SortKey has 15 variants since Verdict was added, and it is declared at query.rs:185.
  - quote: ``SortKey` has 14 variants, `model/src/query.rs:124``
  - evidence: crates/model/src/query.rs:185-218 (Name … Frames, Verdict, Borders)
- L970 [status-stale] The section note covers the import and hashes but not this bullet or the next. The scaled `MinSize` variants and `DECODE_MARGIN` remain, and the thumbnail maker still decodes `MinSize::Upright(0, height * DECODE_MARGIN)`. So thumbnails do not come from a full decode F.
  - quote: `**The DCT-scaled decode is removed everywhere** (decided 2026-11-13, no further check). The codec decodes only at full size, so the scaled variants of `MinSize` (`Sides`, `Upright`, `Fit`), the viewer's `min_size` and its `DECODE_MARGIN` go`
  - evidence: crates/codec/src/decode.rs:71-77, :234-236 (Sides, Fit); crates/render/src/maker.rs:309, :453 (MinSize::Upright(0, height * DECODE_MARGIN)); crates/analysis/src/analyze.rs:217 (MinSize::Sides)
- L982 [missing-symbol] `FileHash::of_reader` was removed. A video's streamed hash is `file_hash_of` in pg-analysis.
  - quote: `and `FileHash::of_reader` already exists for videos (`crates/model/src/analysis.rs:21`)`
  - evidence: crates/model/src/analysis.rs: FileHash has of, to_hex, from_hex only; crates/analysis/src/analyze.rs:51 (streamed hash, file_hash_of); of_reader removed in 8e96dbd4
- L983 [missing-symbol] Neither field exists. The pixel hashes are in `ImageHashes` (the Hashes pass), and ThumbHash is the Placeholders pass's (`placeholders.hash`).
  - quote: ``ImageFacts.pixels` (`crates/model/src/analysis.rs:93`) and `Analysis.thumbhash` (`:41`) become optional`
  - evidence: crates/model/src/analysis.rs:47-60 (Analysis: no thumbhash), :101-117 (ImageFacts { format, file_rating }; ImageHashes { file, pixels })
- L1024 [status-stale] For batched passes, the flush (the catalog transactions) now runs on a scoped `pipeline-write` writer thread inside `pipeline::batched`, separate from the counting sink. The pipeline cites (:123, :131, :166, :211, :266-268, :301-309, :391-398) no longer match a 4,330-line pipeline.rs.
  - quote: `Today the sink (the catalog transactions and the cache writes) runs on the job thread, which has no priority (`crates/jobs/src/service.rs:91-94`).`
  - evidence: crates/jobs/src/pipeline.rs:2235-2244 (batched: "A batch that is due goes to a writer thread"), :2373-2390 (spawn_named "pipeline-write"); run at :1200; StopOnDrop :2782; take :2862; spawn_named sets no priority (:1336-1347)
- L1069 [renamed-or-moved] The values still hold, but both live in named constants elsewhere now.
  - quote: `The import's batch is 500 today (`import/src/lib.rs:18`). The reason is the app's writers' 100 ms busy wait (`crates/app/src/inbox.rs:73`)`
  - evidence: crates/catalog/src/lib.rs:24 PASS_BATCH = 500, used at crates/import/src/lib.rs:373; crates/app/src/inbox.rs:130 BUSY_TIMEOUT = 100 ms
- L1087 [wrong-behavior] Read errors are classified now. `read_error` returns `Failed::new(Class::Read, …)`, and Borders tests `e.is_read()` rather than downcasting.
  - quote: `The read error is recognised by `downcast_ref::<std::io::Error>()`, as Borders does (`borders/src/lib.rs:79`): `read_error` (`jobs/src/pipeline.rs:273-278`) keeps the io error under its "read" context.`
  - evidence: crates/jobs/src/pipeline.rs:2568-2578 (read_error -> Class::Read); crates/borders/src/lib.rs:433 (Err(e) if e.is_read())
- L1096 [renamed-or-moved] The two `KEEP_BYTES` constants are now named separately and have moved. Line 993 (`KEEP_BYTES (96 MB, analyze.rs:64)`) and line 1293 ('the two `KEEP_BYTES`') use the old name.
  - quote: `the analyzer's trims `image` at 96 MB (`analyze.rs:64`). The maker's limit was 18.9 MB (`maker.rs:23, :161-167`)`
  - evidence: crates/analysis/src/analyze.rs:107 `ANALYZER_KEEP_BYTES = 32_000_000 * 3`; crates/render/src/maker.rs:126 `MAKER_KEEP_BYTES = 3072 * 2048 * 3`
- L1132 [wrong-behavior] Scan walk workers run at BelowNormal now, and every pass's options are built BelowNormal in one place. The runner.rs line cites in the table (:430, :464, :522, :536, :561) no longer point at the passes.
  - quote: `Import is already BelowNormal, and Scans is Normal. Moving Scans is not part of this plan.`
  - evidence: crates/scan/src/walk.rs:660 priority::set_current_thread(Priority::BelowNormal); crates/library/src/shared.rs:316-323 pinned_options(...Priority::BelowNormal); doc line 306 note (STORAGE_AND_CLEANUPS B3: every pass BelowNormal)
- L1155 [missing-path] The CLI crate was removed when the headless driver replaced it, so this bullet and the cli.ftl bullet (line 1157) are moot like the flags. The bracketed note covers only `--no-dups`.
  - quote: `The doc comment of `fn thumb_height` (`args.rs:137`, its body at `:138-141`) names `--cap-gb`; that text belongs to `fn cap_gb` (`:143-146`). It is fixed in the same commit.`
  - evidence: crates/cli absent at HEAD (git ls-files); removed in dce78ba0 (2026-11-25, "Headless driver replaces the CLI")
- L1176 [renamed-or-moved] `main!` is in `ir.rs` now, with groups per_file, viewer, catalog, scan, removal and pairing. There is an `ir/pairing.rs`. The group and constant lines have moved, as have the cites in 1178 (`linux.rs:105`, `bench.py:95`), 1180 (`linux.rs:102`), 1184 (`linux.rs:107`) and 1219 (`catalog.rs:41`).
  - quote: ``ir/linux.rs` (the per-file and viewer groups; `main!` at `:107`), `ir/catalog.rs` (`BENCH_LAYOUT` at `:41`; the groups at `:225` and `:265`)`
  - evidence: crates/bench/benches/ir.rs:21 main!(library_benchmark_groups = per_file, viewer, catalog, scan, removal, pairing); ir/linux.rs:110-114; ir/catalog.rs:48 BENCH_LAYOUT, groups at :241, :291, :341; tools/profiling/bench.py:111
- L1181 [wrong-value] `png_rgb` is in pg-codec's fixtures, not pg-testkit (it was already there at 7bdfde57).
  - quote: ``decode_png` (the input made in setup by `pg_testkit::png_rgb`)`
  - evidence: crates/codec/src/fixtures.rs:170 pub fn png_rgb; git grep 'fn png_rgb' 7bdfde57: only crates/codec/src/fixtures.rs
- L1188 [wrong-value] No `perf` crate exists. The current import line adds `container` and `span`. The layer listings below (1190-1207) use the old map: they have no `span`, and they have a `cli:` line for a removed crate. `bench` already sits below `import`.
  - quote: `Stale: `tools/crate-layers.txt` is the current map (its `import` line adds `container` and `perf`).`
  - evidence: tools/crate-layers.txt:55 import: analysis catalog container dedup jobs model platform span; :57 bench line; no perf or cli line; crates/perf removed in 094bc085
- L1195 [wrong-value] `trace` is at line 45 of crate-layers.txt and `client` at line 27. Line 1243 cites them as 'client at L12, trace at L28'.
  - quote: ``trace` stays at L28 and must sit above every line that gains it`
  - evidence: grep -n tools/crate-layers.txt: 27 client: model; 45 trace: platform
- L1219 [wrong-value] The catalog schema is at version 4, with three migrations (v2 to v4) after baseline 1.
  - quote: `The schema is at version 1 today (`schema.rs`: the baseline, with no migrations yet); the phases below add migrations (TO_10 in Phase 3, TO_11 in Phase 4).`
  - evidence: crates/model/src/versions.rs:62 CATALOG_SCHEMA_VERSION = 4; crates/catalog/src/schema.rs:45 BASELINE_SCHEMA = 1, :95-102 MIGRATIONS v2-v4; first migration in 2d4cdcc0 (2026-12-08)
- L1220 [missing-symbol] The gallery CLI subcommands were removed; catalogs are built with `pg-driver run`. The same applies to line 1229 (`gallery import / borders / thumbs --workers 12`). The bench_data.py cites (:155, :139-142) have also moved.
  - quote: `Build a source catalog with the new build: a gallery `scan`, `import` and `thumbs` on a synthetic library (`make_strata.py`, 6.1).`
  - evidence: commit dce78ba0 (CLI removed); tools/profiling/bench_data.py:22-25 (cargo run -p pg-driver -- run --home … --passes scans,import,hashes,pairing / thumbs,placeholders); crates/driver/src/main.rs:303 Run { …, passes, pin_readers, pin_workers }
- L1225 [broken-link] No IMPORT.md exists. The only one was docs/temp/IMPORT.md, deleted in 56bd08c3.
  - quote: `Before any new build opens the `dups2` set (5,937 files, `IMPORT.md` "M1 import"), copy it.`
  - evidence: git ls-files | grep IMPORT.md: none; git log --diff-filter=D: 56bd08c3 (2026-11-12) deleted docs/temp/IMPORT.md
- L1225 [contradiction] 3.4 is superseded (line 447): no version is bumped before the first release, and DUPS_VERSION does not exist (PAIRING_VERSION is 1). The Phase 6 items that depend on the bump are stale: this sentence, 1230 ('the time of the JPEG re-decode (3.4)'), 1233 ('the JPEG re-hash runs once') and 1288 ('the first open of an upgraded catalog (3.4)').
  - quote: `The new build's first open runs the version bump (3.4), so the old side must be captured first.`
  - evidence: doc line 447 (3.4 superseded 2026-11-26); crates/model/src/versions.rs: no DUPS_VERSION, PAIRING_VERSION = 1 (:34)
- L1237 [missing-path] Both files were retired when Python moved to one uv project. The pins are in pyproject.toml's `images` group, and numpy is now 2.5.5.
  - quote: `Python, with Pillow and numpy pinned in `eval/requirements.txt` (`numpy==2.5.4`, `pillow==13.0.0`; CI installs the Pillow pin through `tools/ci/pillow_pin.py`).`
  - evidence: 8561ca80 (2026-11-27) retired eval/requirements.txt and the pip pins; pyproject.toml:50-57 images = [numpy==2.5.5, …, pillow==13.0.0]; tools/ci/pillow_pin.py absent
- L1243 [status-stale] `pg-perf` and `PG_PERF_LOG` are gone too, replaced by the logging pipeline (pg-log/pg-span). pg-trace no longer holds env-gated diagnostics (it is startup stages), and there is no `PG_TRACE` install or `trace.rs`.
  - quote: `` **Superseded 2026-11-17: `PG_PERF_LOG=<path>` in `crates/perf` (`pg-perf`) replaces `PG_METRICS` and the `pg-trace` module below; nothing was built under the old name.** ``
  - evidence: crates/perf absent; removed in 094bc085 (2026-11-30, "one tracing pipeline for logs, spans and perf"); git grep PG_PERF_LOG/PG_TRACE in crates: none; crates/trace/src/lib.rs:1-15 (startup stages; anchor.rs, sink.rs, stages.rs)
- L1273 [renamed-or-moved] The 6.5 spec reads columns the schema no longer has. Names are on `links`. `analysis` has no `pdq` or `thumbhash` (ThumbHash is `placeholders.hash`). `pdq_pairs` has only (a, b, distance), with no `variant`.
  - quote: `The file key is `path_hex + "/" + name_hex`, both from the BLOBs (`folders.path`, `files.name`)`
  - evidence: baseline.sql:391-397 links.name; :20-61 analysis (no pdq, no thumbhash); :229-236 placeholders.hash; :83-88 pdq_pairs(a, b, distance)
- L1280 [renamed-or-moved] The schema is in baseline.sql, and the columns are at lines 71-73.
  - quote: `The REAL columns (`border_sides.straight`, `dev` and `drift`, `schema.rs:598-600`)`
  - evidence: crates/catalog/src/baseline.sql:71-73 (straight REAL NOT NULL, dev REAL, drift REAL)
- L1294 [broken-link] THUMBNAIL_RESAMPLING.md is now a ledger with Summary, Design and Verification sections only, and does not mention mipmaps. The cited sections are in the archived study.
  - quote: `Qt's display mipmap filter (no storage; `THUMBNAIL_RESAMPLING.md` §3.6, §7)`
  - evidence: docs/plans/THUMBNAIL_RESAMPLING.md headings: Summary, Design, Verification; its head: "The last full version is git show a70d174:docs/temp/THUMBNAIL_RESAMPLING.md"; grep -i mipmap: none
- L1296 [status-stale] Fixed: the thumbnail is read and made on one maker in a single `with_maker` closure.
  - quote: ``crates/app/src/images.rs:213-219` calls `read_file` and `make_from_file` in two separate `Makers::with_maker` calls, so the pool may hand the second call a different `Maker``
  - evidence: crates/app/src/images.rs:268-269 ("Read and made on one maker": with_maker(|m| m.make_of_file(...))); introduced in 809183c9 (2026-11-18)
- L1305 [renamed-or-moved] The test is `expected_schemas_follow_the_version` at schema.rs:606, and expected() is now `expected_for`. The TO_10/TO_11 names in the table (1302-1303) predate the per-file `migrations/vN_*.sql` scheme.
  - quote: `Each migration's test compares `expected()` with a fresh schema (`schema.rs:851-865`).`
  - evidence: crates/catalog/src/schema.rs:606 fn expected_schemas_follow_the_version; :317 expected_for; :95-102 MIGRATIONS file entries
- L1311 [contradiction] This conflicts with 3.7 (line 544, `pass-duplicates`), and neither was shipped. The shipped pass strings are `msg-pass-hashes` and `msg-pass-pairing` in crates/wording/locales/en/text.ftl. The ui.ftl lists (1309-1310) are not what shipped either.
  - quote: `- `text.ftl` (Phase 3): `pass-dups`.`
  - evidence: crates/wording/locales/en/text.ftl:69-70 msg-pass-hashes, msg-pass-pairing; ui.ftl:93-103 ui-detect-borders, ui-detect-duplicates, ui-borders-disabled, ui-duplicates-disabled, ui-options-borders-disabled, ui-nothing-to-crop; none of ui-thumbnails-disabled, ui-no-border-here, ui-borders-not-checked, ui-start-option-disabled, ui-feature-*, ui-detect-*-count, ui-pregenerate-thumbnails, ui-dupl-not-checked exist
- L1068 [wrong-value] The field list is incomplete: `Catalog` also holds `_cache: CacheTally`, `role: Role`, `passive: AtomicU64`, `seen: SeenCount` and `indexes_built: Cell<u64>` (core.rs:27-48). The Send argument has to be redone for these fields.
  - quote: `` `Catalog` (`crates/catalog/src/core.rs:32-41`) holds a `rusqlite::Connection` (`unsafe impl Send` at rusqlite `lib.rs:371`), `PathRules` (a closed enum), `Option<Rebuilt>` (`PathBuf`, `String`, `Carried`) and `Option<pg_dbfile::Live>` (a `File`). ``
  - evidence: crates/catalog/src/core.rs:27-48
- L807 [renamed-or-moved] The values still hold, but the cites have moved. So has line 784's `files_source_changed` (`schema.rs:728`), which is now in baseline.sql.
  - quote: ``GROUP_DISTANCE` is 22 (`model/src/pdq.rs:12-16`), the same as `pair!` (`query/src/lib.rs:72-84`).`
  - evidence: crates/model/src/pdq.rs:16 MATCH_DISTANCE = 31, :21-28 group_distance!/GROUP_DISTANCE = 22; crates/query/src/lib.rs:80-93 pair!; baseline.sql:838 files_source_changed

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
- L5 [wrong-value] The line citations were right at 02bbdc55. Nearly every code line they name has moved since, because writers.rs, walk.rs, pair.rs, sql.rs, work.rs, cursors.rs, roots.rs, seen.rs, schema.rs, tx.rs, role.rs, run.rs, rebuild.rs, passes.rs and coordinator.rs all changed. A reader at HEAD lands on unrelated lines.
  - quote: `Line citations were checked against `02bbdc55`.`
  - evidence: At HEAD: walk.rs `walk_leased` is at 2146 (doc :1977), `write_batch` at 838 (:704), `scan_writer` at 881 (:747), the pairing call at 2359 (:2179), `mark_missing` at 2370 (:2190), `folder_rows_upto` at 595/696 (:514/:598), the probe at 1801 (:1633). writers.rs: `record_file` at 800 (:559), `enter` at 677 (:469), FLUSH_FILES at 166 (:59), DISPLACE at 373 (:174), UNSEEN_LINKS at 399 (:200), the change number at 521 (:312), the files_seq assert at 2459-2461 (:1804). pair.rs: SAME_NAME at 868 (:867), REPLACED_BY at 883 (:882), MOVED at 899 (:896/:897), all_volumes at 914 (:912), fresh_rows at 956 (:936). sql.rs: files_to_import at 153 (:141), file_link! at 181 (:169), not_seen! at 197 (:185). work.rs: PRESENT at 455 (:448), the import list at 457 (:450). tx.rs commit at 99 (:83-94). schema.rs: SETTINGS at 151-152 (:147-148), mismatch at 375 (:370). role.rs DEFAULT_KIB at 62 (:61). roots.rs: prior_states at 418 (:408), mark_missing at 337 (:327). seen.rs: probe at 64 (:53-67), folder_rows_upto_on at 135 (:117-157). run.rs walk_paced at 144 (:131). rebuild.rs: make_index at 1711 (:1709), PreparePhase::Index at 1301 (:1299). coordinator.rs park at 1344 (:1341). passes.rs: the Preempted return is at ~298-300 (:292-294).
- L74 [wrong-value] The `eval/catalog-ceiling/src/sqlite.rs` citations come from an uncommitted working tree that predates the CEILING_APP_PRAGMAS block. They do not match the file as committed in eed7b881, which is unchanged at HEAD. Bulk A's settings are at :180, not :174-178; lines 174-179 are now the app-PRAGMAs branch. Bulk A drops its triggers at :196-198, not :188-191. Bench S's live() is at :266-282, and its writers' 64 MiB cache at :310, not :303.
  - quote: `25M (`eval/catalog-ceiling/src/sqlite.rs:267-276, 303`)`
  - evidence: `git show HEAD:eval/catalog-ceiling/src/sqlite.rs`: line 180 holds the bulk PRAGMAs ('journal_mode = OFF; ... foreign_keys = OFF'). Lines 174-177 hold the CEILING_APP_PRAGMAS comment and branch. Lines 196-197 are the `DROP {} {name}` loop. Line 266 is `pub fn live`. Line 310 holds `cache_size = -65536`. `git diff eed7b881 HEAD -- eval/catalog-ceiling` touches only README.md.
- L55 [wrong-behavior] 'Today's path' describes the code at 02bbdc55, and much of it is no longer true. The stage is now held in memory and written to temp.scan_new only at the commit, in multi-row inserts (R3). `ScanWriter::classify` finds a batch's new identities in one statement per volume, so new files skip the `known` lookup (R3). A first import's rows are written settled, so the end pairing reads none of them (step 3, R1). The walk's page cache is 64 MiB (`WALK_CACHE_KIB`, row K), not the lane's 8 MiB. The list of candidates at lines 88-95 still names the 8 MiB lane cache as a current cost.
  - quote: `**Today's path.**`
  - evidence: writers.rs:44-78 (stage in memory, written at the commit), writers.rs:138 (STAGE_ROWS multi-row inserts), writers.rs:755-765 (`classify`, UNKNOWN_IDENTITIES), seen_count.rs:25 (SETTLED), pace.rs:16 (`WALK_CACHE_KIB = 64 * 1024`), run.rs:173 (`cache_at_least(WALK_CACHE_KIB)`)
- L30 [renamed-or-moved] 856bea70 (R6) renamed the test to `a_first_import_sets_its_indexes_aside_and_makes_them_again_unless_stopped`. The behaviour changed with it: a stopped walk no longer builds, so 'however it ends' is no longer true.
  - quote: ``Catalog::build_set_aside` when the walk ends however it ends; set `deferred_ddl::DEFERRABLE`; test `a_first_import_sets_its_indexes_aside_and_makes_them_again_however_it_ends``
  - evidence: `git log -S a_first_import_sets_its_indexes_aside_and_makes_them_again_however_it_ends` shows 34674adb (added) and 856bea70 (removed). crates/scan/src/tests.rs:524 holds `fn a_first_import_sets_its_indexes_aside_and_makes_them_again_unless_stopped`. run.rs:227-236 builds 'however the walk ended (complete or failed), unless it was stopped'.
- L31 [wrong-behavior] R6 (856bea70) superseded this. A stopped walk, whether by the app's close or a preemption, makes no index: the running build is interrupted and the rows stay owed. Only a failed walk builds before it returns. Prepare also no longer always builds orphaned rows: it leaves them owed when a pending walk will continue a first import (`left_to_a_continuation`). Row 1 says the same at line 27 ('`open.rs` Prepare builds the rows of walks whose lease is gone') and is unconditional in the same way.
  - quote: `A stopped or failed walk builds before it returns; a crash's are built by the next Prepare once the dead lease has expired`
  - evidence: run.rs:227-236 ('unless it was stopped (the app closing, a preemption: R6)'). deferred_ddl.rs:11-14 and 127-128 (a stop interrupts the build and its row stays owed). open.rs:369-375 (`if owed && !crate::deferred_ddl::left_to_a_continuation(&conn, rules)?`). FIRST_IMPORT_FOLLOWUPS_PLAN.md row C6 also calls §5's preempted-walk sentence stale.
- L48 [wrong-behavior] A failed walk also builds its set-aside indexes. The only case that skips the builds is a stop.
  - quote: ``pg_scan::run` builds only when the walk completed`
  - evidence: run.rs:227 ('The indexes set aside are made again however the walk ended (complete or failed), unless it was stopped'). run.rs:233-243: the build runs on Ok and on Err, and only `stop` cuts it. FIRST_IMPORT_FOLLOWUPS_PLAN.md C6 calls this phrase wrong.
- L39 [status-stale] Step 6's tracing half is built: the spans `scan.defer` and `scan.index` exist, and `scan.batch_flush` was split so the catalog's flush is `scan.flush_staged`. The docs half has not been done: LOGGING.md names none of these steps, and LIVE_SCAN_VIEW_PLAN step 2 and DATABASE.md §9 do not record settled first imports.
  - quote: `| 6 | Tracing and docs | Not started | — | — |`
  - evidence: deferred.rs:46 (`"scan.defer"`), deferred_ddl.rs:159 (`"scan.index"`), tx.rs:23 (`scan.flush_staged`). `git grep 'scan\.(index|defer|flush|batch_)' -- docs/reference/LOGGING.md` returns nothing.
- L432 [contradiction] Rows R1-R3 and R6 cite code that does not exist at 41071774: `first_walk_continues`, `adopt_orphaned`, `Settling::NewFolders`, `left_to_a_continuation` and the `sqlite3_interrupt` watcher. All of it landed in 856bea70.
  - quote: `Citations in this section and in rows R1–R6 and M7 are at `41071774`.`
  - evidence: `git grep -l first_walk_continues 41071774 -- crates` returns 0 files; adopt_orphaned, sqlite3_interrupt, NewFolders and left_to_a_continuation also return 0 at 41071774. Each has 1-5 files at HEAD and was added by 856bea70.
- L462 [status-stale] R1 has been built. A continued first import now keeps V2 by adopting the owed indexes, and settles the new files of the folders it makes. Only L and R2 stay off. The sentence still reads as current behaviour.
  - quote: `**What the next start does:** it walks `E:\` again from the top on a catalog that is no longer empty, so every first-import speedup is off (V2, L, step 3, the skipped pairing)`
  - evidence: deferred_ddl.rs:222-246 (`first_walk_continues`: kept are the set-aside indexes and settled writes for new folders; L and R2 are not kept). Status row R1, built 2026-12-10.
- L391 [contradiction] This was measured before step 3 and contradicts the step-3 results earlier in the same doc. As built, step 3's rule is per folder, so a second root's walk settles too: the 'After step 3' table shows its pairing at 0.00 s (49.6 s total), and line 265 says 'A second root settles as a first import does'. The V1/V2 table makes the same claim at line 172 ('step 3 only on an empty catalog').
  - quote: `A second root costs about a first import of its size: its pairing runs in full, because step 3's empty-catalog rule doesn't apply. Its cost is the second root's pages × its own folders, so P (the join) serves it, and step 3 doesn't.`
  - evidence: Doc lines 261 and 265; step 3 'As built' at lines 587-591 ('a library folder added beside others settles too'); roots.rs:596-619 (`settling` and `holds_no_link` are per root).
- L503 [status-stale] Row W is built. Every background pass's batch, the pairing's pages and the sweep's marks now begin through `background_transaction`, which holds the WAL under the ceiling. The present tense contradicts row W.
  - quote: `The walk and the pairing don't hold the WAL under D18's ceiling: only `WriteBatch` does (`batch.rs:134`; used by the upgrade).`
  - evidence: batch.rs:153 (`background_transaction`), tx.rs:11 and 42, pair.rs:736, roots.rs:770 and 828. Test `a_walks_batches_pairing_and_sweep_hold_the_wal_under_its_ceiling` (roots.rs).
- L561 [wrong-behavior] Step 1 still reads as the plan, but it was built differently. The table is migration v3, not a baseline.sql edit, and has a `scan INTEGER NOT NULL` column instead of `why`. There is no `Catalog::deferred() -> BTreeSet<&str>`: the reads are `deferred_ddl::missing` and `gate`. `make_index` was not factored into `build_owed`: the builds are `deferred_ddl::build`/`build_orphaned`, and rebuild.rs's `make_index` is unchanged. The status row records the as-built design, but this step text does not.
  - quote: `- **`crates/catalog/src/baseline.sql`:** a new table `deferred_ddl(name TEXT PRIMARY KEY, kind TEXT, sql TEXT, why TEXT)`, modelled on `rebuild_ddl` (`rebuild.rs:90-95`).`
  - evidence: crates/catalog/src/migrations/v3_deferred_ddl.sql (`scan INTEGER NOT NULL`), schema.rs:99 (Migration v3), deferred_ddl.rs:57, 70, 86 and 129. `git grep build_owed HEAD -- crates` and `git grep 'fn deferred(' HEAD -- crates/catalog` find nothing. rebuild.rs:1711 still holds `make_index`.
- L633 [wrong-behavior] Step 4 still reads as the plan and conflicts with the build and with D2, D7 and R6. There is no size threshold: D2 was decided as 'empty catalog only' and widened by D7 to a continued first import. The builds after `walk_leased` do not run when the walk was stopped (R6), and the function is `build_set_aside`, not `build_owed`. The planned test 'a preempted walk still builds D' contradicts R6. `walk_paced` is at :144.
  - quote: `- **`crates/scan/src/run.rs`, `walk_paced`** (:131), when `first_import` holds and a size estimate is at or above the   threshold (D2):`
  - evidence: run.rs:144 and 199-206 (`set_aside_indexes` after the lease; `build_orphaned`), run.rs:227-244. deferred.rs:43 and 99. Doc D2 (lines 795-798) and R6 (line 48).
- L649 [wrong-behavior] R6 reversed this. A preemption is a stop, and a stop interrupts the builds and leaves D owed. The same step's first bullet ('`Prepare` finds rows in `deferred_ddl` and builds them') also no longer holds when a pending walk continues the first import.
  - quote: `- **A preempted walk** (`passes.rs:292-294`) builds D before it returns, so a preemption never leaves D owed.`
  - evidence: run.rs:227-232 ('unless it was stopped (the app closing, a preemption: R6)'), open.rs:369-375 (`left_to_a_continuation`). FIRST_IMPORT_FOLLOWUPS_PLAN.md C6: '`FAST_FIRST_IMPORT_PLAN.md` §5's "a preempted walk builds D before it returns" is stale'.
- L346 [missing-path] No `link_insert_probe` exists anywhere in the repo or its history. The 4.5 µs figure cannot be traced to a committed probe.
  - quote: `4.5 in `link_insert_probe`'s isolated batches`
  - evidence: `git grep link_insert_probe HEAD` matches only this doc's line 346. `git log --all -S link_insert_probe` shows only 1f962907, which added this doc line.
- L134 [status-stale] The thumbnail query that reads `files_seq` exists: `Catalog::thumb_candidates` with a checkpoint (`f.seq > ?1`). It existed at 02bbdc55 too (work.rs:83, 95), and row 2 now gates it on `files_seq`. The 'Not verified' item at line 825 is stale for the same reason.
  - quote: `the thumbnail view's seq range (`writers.rs:1804`; the cache's own query not found)`
  - evidence: work.rs:79-99 at HEAD: `thumb_candidates`, gated by `deferred_ddl::gate(&self.conn, &["files_seq"])` at :91 when `since` is set; its SQL includes `f.seq > ?1`. `git grep 'f.seq > ?1' 02bbdc55 -- crates/catalog/src/work.rs` gives :95.
- L825 [status-stale] The query has been found and gated: `thumb_candidates` with a checkpoint reads `files_seq` (work.rs:84-109), and row 2 gates it.
  - quote: `- The thumbnail cache's query that reads `files_seq` (`writers.rs:1804` says one exists; it wasn't found).`
  - evidence: work.rs:82-91 ('Gated with `since`: `Error::IndexesSetAside` while a first import's walk has the change index set aside'). Status row 2 lists `thumb_candidates (with a checkpoint)`.
- L99 [wrong-value] The BOUNDED_MEMORY_PLAN.md line citations have moved by 2-3 lines since 02bbdc55. The RAM rule is now at :401-406, D18 at :711 (cited :709), and the schema-in-place rule at :410-412 (cited :407-409).
  - quote: `(`BOUNDED_MEMORY_PLAN.md:399-404`)`
  - evidence: `git grep -n` at HEAD: 'RAM does not grow with the library' :401, 'Working sets are fixed' :403, 'The schema is edited in place' :410, '**D18. WAL.**' :711. At 02bbdc55 they were :399, :401, :408 and :709.
- L719 [wrong-value] The LIVE_SCAN_VIEW_PLAN.md line citations no longer match: 7b9b2a3d added 28 lines. Steps 1-14 are now at :73, :90, :132, :142, :152, :165-258, :259 and :285. The tree count at line 138 is now :137, the property test at line 627 is :300, and the offscreen run at line 774 is :330-338.
  - quote: `| Step (`LIVE_SCAN_VIEW_PLAN.md`) | V1 | V2 |`
  - evidence: `git grep -n '^###' HEAD -- docs/plans/LIVE_SCAN_VIEW_PLAN.md`: step 1 :73, 2 :90, 3 :132, 4 :142, 5 :152, 6 :165, 12 :259, 14 :285; Equivalence property test :300; End to end :330; FOLDER_COUNTS bullet :137. At 02bbdc55 they were :69, :85, :126, :135, :144, :156, :241, :263, :276, :303 and :130.
- L704 [other] Migration v4 (row T) replaced `links_file_inserted`, `links_file_updated`, `links_file_deleted`, `links_unpark_writes_new` and the other unpark triggers. Their live bodies are no longer the baseline.sql ones the doc cites at :776-784 and :1262-1265, and they no longer use `ORDER BY mtime DESC, size DESC LIMIT 1`. The same applies to the trigger citations at line 92 ('the trigger subqueries (`baseline.sql:776-784`)') and line 546 (step 0's trigger bodies).
  - quote: `| Trigger (`baseline.sql`) | State it keeps | Set-based recompute after the load | Reuse |`
  - evidence: crates/catalog/src/migrations/v4_link_triggers_unsorted.sql: DROP/CREATE of links_file_inserted (max(mtime), then max(size)), links_unpark_writes_new (`WHEN EXISTS …`), etc. schema.rs registers it.
- L523 [status-stale] The recommendation still reads as pending, but it has been carried out. D1 was decided on 2026-12-09 (V2 with W), and P, step 3, V2 (steps 1, 2, 4 and 5) and W are all built.
  - quote: `**Build P first, then step 3. V2's deferral after that, if the user wants the third of the walk it gives** (D1 is the user's decision).`
  - evidence: Status rows P, 3, 4, W, D1 (lines 24-30). User decisions D1 (line 794).
- L784 [contradiction] The risk describes the step 3 rule as planned, not as built. The built rule is per folder and depends on no other lease ('no other lease matters', line 591). A DISPLACE un-settles the walk's rows (`writers::unsettle`) rather than voiding the rule. The property test `a_settled_first_walk_ends_as_the_one_the_pairing_decides` exists. The first risk's 'M3 decides' for D18 was also settled by the 2026-12-09 decision on builds and D18 (line 801).
  - quote: `- **Step 3's proof** rests on "no other scan lease" and "no `DISPLACE`". The property test must cover followed links and   identities shared across roots (`writers.rs:610-613`).`
  - evidence: Doc lines 587-597 (as built). writers.rs:298 (`fn unsettle`). pair.rs (test `a_settled_first_walk_ends_as_the_one_the_pairing_decides`). Doc line 801 (builds exception decided).
- L474 [other] 'HEAD' here means the HEAD of 2026-12-10 (41071774), but HEAD is now 96717839. The table rows 'First import, HEAD' read as if they measured today's HEAD. The 'new' build measured is 856bea70's content.
  - quote: ``first_import_probe` at 1M, HEAD `41071774` (`D:\pg-measure\fip\bin-41071774`) against the build with R1–R3, R6,`
  - evidence: `git rev-parse HEAD` is 96717839. 856bea70 (2026-12-10 09:27) is the commit that added R1-R3 and R6.
- L41 [status-stale] The plan does not mention the second partial E: import of 2026-12-10 on 856bea70: 55.8M files, 112,790 folders, paused at 2,534 s. That run measured this plan's R2, R3 and R6. FIRST_IMPORT_FOLLOWUPS_PLAN.md records it and names a row M8 here that does not exist yet. Context's 'Measured' list (lines 67-69) also stops at the 2026-12-09 run.
  - quote: `| M6 | Real E: run with the chosen variant | Measured 2026-12-09 (partial: paused, then stopped by closing the app at 12,654,803 of E:'s ~97.6M files) |`
  - evidence: FIRST_IMPORT_FOLLOWUPS_PLAN.md lines 1-10 (run log 20261210-124336-083-101516; build inferred 856bea70) and row V1 (':180', 'a new FAST_FIRST_IMPORT_PLAN.md row M8 (Results: M8)', 'M6 records only the 2026-12-09 run').
- L141 [status-stale] FIRST_IMPORT_FOLLOWUPS_PLAN.md W10 has since checked the planner's choice. The name lookups (writers.rs:602, seen.rs:77) seek `links_file`, not `links_name`, and W10 asks for this line and :145 to be corrected. The 'Not verified' item at line 824 ('Which index the planner takes for the `known` and `probe` subqueries') is stale for the same reason.
  - quote: `| `links_name` :495 | yes | maybe the `known` and `probe` subqueries (`writers.rs:389`, `seen.rs:63`); the planner's choice is unchecked | The census decides |`
  - evidence: FIRST_IMPORT_FOLLOWUPS_PLAN.md row W10: 'the name lookups (`crates/catalog/src/writers.rs:602`, `seen.rs:77`, …) already seek `links_file`' and 'fix … `FAST_FIRST_IMPORT_PLAN.md:141` and `:145` (which call it a candidate for `known` and the probe)'.
- L145 [wrong-value] Four `files` indexes are keyed by file reference, not three: `files_identity (volume, file_ref)`, `files_to_import`, `files_present_order` and `files_borders_due`. The table also marks `files_identity` as random-order. The 'three' leaves out `files_identity`.
  - quote: `These are two of the three indexes keyed by file reference, which are the random-order inserts (inferred).`
  - evidence: baseline.sql:441 (`files_identity ON files(volume, file_ref)`), 503, 506 and 509. Doc line 133 ('yes, in random order').
- L736 [wrong-behavior] The E:-shaped generator was built in the bench probe, not in `crates/scan/src/synthetic.rs`. synthetic.rs's `generate(rules, root, folders, files, unreadable)` has no Pareto sizing or hard links.
  - quote: `  - Its generator is extended to E:'s shape: Pareto folder sizes, about 170 files per folder, some hard links (copy the     shape of `eval/catalog-ceiling/src/gen.rs`).`
  - evidence: crates/bench/examples/first_import_probe.rs:604-608 (`fn generate`, 'Pareto sizes (shape 1.2)'), crates/scan/src/synthetic.rs:16 (`generate` with no Pareto or hard-link logic).

**Owner decisions:**

- {"line":47,"question":"Should row R5 (the pipelined writer) be marked withdrawn, as FIRST_IMPORT_FOLLOWUPS_PLAN proposes, or stay 'Not started, judged after R4'?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md (W1 discussion, line ~230) says '`FAST_FIRST_IMPORT_PLAN.md` R5 is withdrawn with it (V1 records it)', because the walk's thread is the writer in that plan's design. That plan is 'Nothing here is started', so the withdrawal is a proposal until the user decides."}
- {"line":800,"question":"Should D4 (owed builds in Prepare), D7 (widen D2 instead of a resume frontier) and D8 (INSERT triggers per batch) be marked reopened or narrowed here?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md opens D13 'where owed index builds run (reopens FAST_FIRST_IMPORT_PLAN.md D4)', offers options that reopen D7 (lines ~491-507), and narrows D8 ('D8 (FAST_FIRST_IMPORT_PLAN.md), narrowed: two aggregate triggers stand down during the batch's flush', W9). Code has half-answered D4 already: R6 makes Prepare leave owed rows to a continuing walk."}
- {"line":39,"question":"For rows 6 and 7: give each row a scope and close it with pointers, or do the remaining work?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md row V2 says rows 6 and 7 are 'Not started' while R1-R3 and R6 are built. It proposes that row 6's tracing be that plan's O rows and V5, and row 7's verification its V3. Row 6's tracing spans (`scan.defer`, `scan.index`) already exist; LOGGING.md and the other plan docs were never updated."}
- {"line":3,"question":"Re-stamp the Record header at HEAD and re-check every line citation, or keep the 02bbdc55 citations and label them historical?","context":"Most code citations in Context, the index table, Steps and the V1 sections are correct at 02bbdc55 and have moved at HEAD. The Status rows and M6 refer to 41071774 and 856bea70. A single re-stamp means re-checking a few hundred line numbers."}

## IMAGE_QUALITY_PLAN.md 1-187

agent a877efc8f16820f20

**Summary:** The plan's status (Not started) is still accurate. But its pipeline assumptions are stale: the import no longer decodes, so there is no single pixel pass or import decode to reuse. The 'baseline edit' rule for new columns was replaced by migrations in 2d4cdcc0. The JPEG-quality reader it needs already exists in pg_codec::encode but is attributed to exiftool/metadata. The PDQ groups it builds phase 4 on do not exist (only pairs).

- L3 [stale-commit-or-date] The header vouches for content that has since changed. The version and schema rule that this plan's Design and Phase 2 restate changed after ae108879. On 2026-12-08, commit 2d4cdcc0 froze the catalog baseline at version 1 and made every layout change a migration. Several other claims in the plan were also already untrue at ae108879 (see the findings below).
  - quote: `> Record: content as of commit `ae108879`, 2026-11-26.`
  - evidence: git log -- crates/model/src/versions.rs shows 2d4cdcc0 (2026-12-08) 'a new table is a migration', then 34674adb and 1f962907. versions.rs:12-14 now say the baseline is frozen and each change is a migration. CATALOG_SCHEMA_VERSION = 4 (versions.rs:62).
- L12 [wrong-behavior] The import computes no pixel facts and decodes nothing. Pixel work happens in separate passes after the import: Hashes (a decode at hashing size), Thumbs, Placeholders and Borders (a full-size decode). This has been true since 5fcff8bb (2026-11-17).
  - quote: `computed once on import like the other pixel facts`
  - evidence: crates/analysis/src/analyze.rs:1-3: 'What the import computes from one file ... with no decoding. The pixel work (the duplicate hashes, the thumbnails, the placeholders, the borders) is a pass of its own after the import.' analyze.rs:141-143: analyze() is 'from its header alone: no pixels are decoded'. DECODE_ONCE_PLAN.md:22 'Superseded 2026-11-17 (commit 5fcff8bb): the import decodes nothing'.
- L57 [wrong-behavior] The import does no decode, so there is none to reuse. The only full-size decode at stored resolution, which the Measures section needs, is the Borders pass's decode_stored_into. The Hashes pass decodes DCT-scaled to at least 512x320, upright. DECODE_ONCE_PLAN's one-decode design is a record and is superseded in part.
  - quote: `The quality pass must reuse the decode the import already does, not decode a second time (see `docs/plans/DECODE_ONCE_PLAN.md`).`
  - evidence: analyze.rs:248-279 (find_borders: MinSize::Full, decode_stored_into). analyze.rs:211-222 (hash_decoded: MinSize::Sides(DECODE_MIN_LONG, DECODE_MIN_SHORT)). crates/model/src/analysis.rs:169-171 (512/320). DECODE_ONCE_PLAN.md:4-6 and :22 (superseded notes).
- L59 [wrong-behavior] Neither crate reads the Software tag or the JPEG quantization tables. crates/exiftool is a -stay_open ExifTool driver used only for writes. crates/metadata's own EXIF reader reads only rating, date, orientation and frame count. The JPEG quantization-table reader that measure 7 needs already exists elsewhere, as pg_codec::encode::jpeg_quality (IJG luma tables scaled by quality, read from the DQT before the scan), and the list does not name it.
  - quote: `- `crates/exiftool`, `crates/metadata`: `Software` tags, JPEG header access.`
  - evidence: crates/exiftool/src/lib.rs:1-3 ('for the writes that need its tags'). crates/metadata/src/lib.rs:1-10 ('only the tags used here'). git grep -i software over crates/metadata and crates/exiftool finds nothing. crates/codec/src/encode.rs:156-235 (IJG_LUMA, ijg_luma, pub fn jpeg_quality, jpeg_luma_table, dqt_luma), added in 724a8820.
- L60 [contradiction] This contradicts the Design section (line 104) and versions.rs. Nothing is bumped before the first release, so new facts do not bump a version. The registry also covers every persisted artifact (cache, prefs, schema, keys, replay format), not only analysis versions.
  - quote: `- `pg_model::versions`: the registry of what each analysis version computes. New facts bump it, and existing images   are re-analyzed in place.`
  - evidence: crates/model/src/versions.rs:1 ('The versions of every persisted artifact') and :5-12 ('Before the first release nothing versioned is bumped ... Docs and plans write such a change as an edit at version 1, never as a bump'). Line 104 of this plan says 'No version bump'.
- L88 [contradiction] borders.rs has no Laplacian-variance measure to share. Its detail measure is a line's mean gradient (on gray sums), so 'Shared with borders.rs' and line 54-55's 'should be shared, not duplicated' describe a shared measure that does not exist in the form named here.
  - quote: `8. **Blur.** Variance of the Laplacian, computed on the luma plane, normalised by the image's mean luminance. Shared    with `borders.rs`.`
  - evidence: crates/analysis/src/borders.rs:10 ('A line is *blurred* if its detail (mean gradient) is far below the image's central detail'). Grep for 'laplac|variance' in crates/analysis/src finds nothing.
- L91 [wrong-behavior] There are no PDQ duplicate groups today. The pairing pass stores tier-1 pairs (pg_import::pairs, pg_dedup::join). UnionFind has no caller outside its crate. Groups are a planned M3 feature, to be grouped by multicut over verified edges.
  - quote: `10. **Duplicate comparison (phase 4).** For each PDQ near-duplicate group, compare measure 1 across members.`
  - evidence: crates/import/src/pairs.rs:1-3 (the pairing pass stores pairs). git grep UnionFind finds callers only in crates/dedup. docs/plans/BOUNDED_MEMORY_PLAN.md:1752-1756 ('Today there is no grouping pass ... Groups are still a planned feature (docs/plans/PLAN.md M3, docs/plans/IMAGE_QUALITY_PLAN.md phase 4)').
- L99 [wrong-behavior] No single pixel pass exists. The pixel facts are written by separate passes: Hashes (pixel_hash and PDQ, from a 512x320-minimum upright decode), Placeholders and Borders (full-size stored decode). ImageFacts is the header-only import's, not a pixel fact.
  - quote: `written by the same pixel pass that writes the other pixel facts`
  - evidence: crates/analysis/src/analyze.rs:1-3 and :165-279. crates/model/src/analysis.rs:98-99 ('Its duplicate hashes are the Hashes pass's ... not the import's') and :108-109 ('The Hashes pass makes them (pg_import::hashes); the import does not').
- L104 [status-stale] Since 2d4cdcc0 (2026-12-08) the catalog's baseline is frozen at version 1. Each change to its layout is a migration that raises CATALOG_SCHEMA_VERSION, which is now 4. New quality columns or a new table would be a migration, not a baseline edit.
  - quote: `a new measure is a change at version   1, and the stored columns are a baseline edit.`
  - evidence: crates/model/src/versions.rs:5 ('nothing versioned is bumped, but the catalog's schema') and :12-14 ('its baseline is frozen at version 1 and each change to its layout is a migration, one version each'). versions.rs:62 CATALOG_SCHEMA_VERSION = 4. Commit 2d4cdcc0 message: 'The baseline is frozen at version 1'.
- L105 [wrong-behavior] Catalog::mark_pending marks files due for the import again (files.pending). The import is header-only, so marking files pending does not by itself re-run a full-size pixel measure. The borders pass, for example, is driven by its own flag (files.borders_due). versions.rs says a development build's analyses are 'deleted and made again by hand'.
  - quote: `Existing images of a development catalog are re-analyzed by asking for   it (`Catalog::mark_pending` over every file, or a catalog made again), not by a changed version.`
  - evidence: crates/catalog/src/work.rs:889-892 ('Make these files due for the import again (files.pending) ... after a fix to what the import reads'). crates/borders/src/lib.rs:1-2 (the borders pass runs on 'every file after a new detector (files.borders_due)'). versions.rs:10-11.
- L111 [wrong-value] docs/perf/budgets.json is a one-off comparison budget for the notifications work ('Used once'). Its entries are scan_walk, import_flush, pending_import, inbox_refresh and pending_thumbs. It has no per-image analysis or pixel-pass budget to measure a quality pass against.
  - quote: `Measure the   cost in phase 1 against `docs/perf/budgets.json` before deciding on subsampling or a size cap for the spectrum.`
  - evidence: docs/perf/budgets.json:2 ('The notifications work's first milestone ... against the baseline recorded before it ... Used once'). Its budget keys are lines 4-28.
- L113 [wrong-value] As written, `cargo clippy -D warnings` is not a valid invocation: -D goes after `--`. The project's lint is `just lint`, which runs `cargo clippy --workspace --all-targets --locked -- -D warnings` plus feature variants.
  - quote: `Run `cargo test` for the touched crates and `cargo clippy -D warnings`.`
  - evidence: tools/lint.py:21 ["cargo", "clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"]. justfile:172 (lint recipe).
- L129 [contradiction] TEST_SET.md describes sets kept outside the repo: the images in $PG_ROOT/datasets (D:\PhotoGallery\datasets\pinterest), with labels as folders there. Raw outputs go in D:\PhotoGallery\eval. docs/eval/ holds only the results documents. Following the cited doc, the images would not go in docs/eval/.
  - quote: `The labelled set and its labels go in `docs/eval/` (see `docs/eval/TEST_SET.md` for how eval sets are kept).`
  - evidence: docs/eval/TEST_SET.md:5 and :17-18 (copied to D:\PhotoGallery\datasets\pinterest; labels are dups2/ and similar_but_not_dups/ folders). eval/README.md:3 ('results go in the matching doc under docs/eval/') and :14-15 (data in $PG_ROOT\datasets, outputs in $PG_ROOT\eval). git ls-files docs/eval lists only MODELS.md, TEST_SET.md and VERIFIER.md.
- L146 [wrong-behavior] There is no single 'existing pixel pass'. The pass with full-size stored pixels already decoded is the Borders pass (Analyzer::find_borders). The Hashes pass's pixels are DCT-scaled and upright, so they do not suit measures 'at full stored resolution'.
  - quote: `- Compute them in the existing pixel pass, on the already-decoded pixels. No second decode.`
  - evidence: crates/analysis/src/analyze.rs:248-279 (find_borders, MinSize::Full) versus :211-222 (hash_decoded, MinSize::Sides(512, 320)).
- L147 [status-stale] New catalog columns are now a migration, not a baseline edit (2d4cdcc0). Marking files pending re-runs only the header-only import and would not, by itself, make a pixel pass measure them.
  - quote: `- Store the raw measures in the catalog (a baseline edit, no version bump), and mark the development catalog's files   pending so they are measured.`
  - evidence: crates/model/src/versions.rs:12-14 and :62. crates/catalog/src/work.rs:889-891. crates/borders/src/lib.rs:1-2 (borders_due drives the borders pass).
- L156 [renamed-or-moved] The app has no 'info panel'. The per-file panel is the viewer's details panel (pg_model::details, catalog browse/read/details.rs).
  - quote: `Start with a single "quality" filter with reasons shown in the info panel.`
  - evidence: crates/model/src/details.rs:1 ('What the viewer's details panel and the border overlay show of one file'). crates/catalog/src/browse/read/details.rs:1. No QML or Rust names an info panel.
- L161 [wrong-behavior] No PDQ groups exist. The pairing pass stores pairs, and grouping is planned (PLAN.md M3) but not built. BOUNDED_MEMORY_PLAN cites this phase as depending on that future grouping.
  - quote: `- Use the existing PDQ groups to compare measure 1 across members, as described in measure 10.`
  - evidence: docs/plans/BOUNDED_MEMORY_PLAN.md:1752-1756 ('Today there is no grouping pass ... Groups are still a planned feature (PLAN.md M3, IMAGE_QUALITY_PLAN.md phase 4)'). crates/import/src/pairs.rs:1-3.

**Owner decisions:**

- {"line":99,"question":"Which pass should compute and own the quality measures: the Borders pass (it already has a full-size stored decode), or a new Quality pass with its own due flag, toggle and round position?","context":"The plan assumes one import-time pixel pass, which no longer exists. Today the only full-size stored decode is Analyzer::find_borders in the Borders pass. That pass is skipped while border detection is off (DECODE_ONCE_PLAN 2.9 note: round Crops, Cuts, Scans, Import, Thumbs, Hashes, Pairing, Borders). So putting the measures there ties them to the borders toggle."}
- {"line":105,"question":"How should a development catalog get measured again: through a dedicated due flag (like files.borders_due), by Catalog::mark_pending, or by making the catalog again? And should the measures get their own QUALITY_VERSION in pg_model::versions?","context":"The plan says mark_pending, but that re-runs only the header-only import. versions.rs says a development build's analyses are deleted and made again by hand. The answer depends on the pass chosen above."}
- {"line":133,"question":"Where should the Python prototype live: tools/, as the plan says and as the removed tools/borders.py did, or eval/, where the repo's eval Python, its venv (venv-eval) and its test recipe (just test-eval) are?","context":"tools/README.md says its scripts are standard-library Python unless a row says otherwise. eval/README.md says 'Python is used only here' for evaluation work. A numpy/FFT prototype run against a labelled set fits either location, but the plan names only tools/."}
- {"line":159,"question":"Should phase 4 be built on stored pairs now, or wait for the PLAN.md M3 duplicate groups (multicut over verified edges)?","context":"Measure 10 and phase 4 assume PDQ groups, which do not exist. BOUNDED_MEMORY_PLAN 6.x names this phase as a consumer of the future grouping. Open question 3 (whether phase 4 is wanted at all) is still unanswered."}

## HEADLESS_SESSION_PLAN.md 1-192

agent a7b42a772121fe067

**Summary:** The plan shipped (dce78ba0, 360f5968, 310eb178). Its 'as built' notes cover the names and `--until-idle` but nothing else, so many design claims are wrong as built: the writer flag is on StartConfig, `run_until_quiescent` and default homes don't exist, and the pass names differ. The Part C link is broken, the '(planned)' test labels are wrong, and the perf/PG_PERF_LOG text was removed from the code after the record header's commit. PROFILING.md still carries a CLI recipe that phase A2 was meant to rewrite.

- L3 [stale-commit-or-date] The record header vouches for content that has changed since 3ee33730. After it: the Part C plan was deleted (89bd8f23, 2026-11-28 21:37, after 3ee33730), and `--perf`, the `perf` subcommand and `PG_PERF_LOG` were removed (094bc085, 2026-11-30). `pg-driver` also gained `log open|summary|tail|steps|units|windows|trace` and `sample`. The doc still describes `perf` and `PG_PERF_LOG` as part of the driver.
  - quote: `> Record: content as of commit `3ee33730`, 2026-11-28.`
  - evidence: git merge-base --is-ancestor 3ee33730 89bd8f23 succeeds. The 094bc085 message says "The old gallery.log API, the pg-perf crate, PG_TRACE, PG_PERF_LOG and --perf are removed; `pg-driver log summary|open|tail` replace them". crates/driver/src/main.rs:62-156 has no Perf command.
- L5 [broken-link] docs/plans/ADAPTIVE_READERS_PLAN.md no longer exists. It was deleted when the adaptive readers plan was closed. Other live docs cite its last revision as `0268efdd:docs/plans/ADAPTIVE_READERS_PLAN.md`, and tools/check_doc_refs.py accepts that form.
  - quote: `The other parts are `STORAGE_AND_CLEANUPS_PLAN.md` (Part B) and `ADAPTIVE_READERS_PLAN.md` (Part C).`
  - evidence: git ls-files has no ADAPTIVE_READERS_PLAN.md. git log --diff-filter=D shows 89bd8f23 "Close the adaptive readers plan: delete it, keep its results". docs/reference/IO.md:5 cites `0268efdd:docs/plans/ADAPTIVE_READERS_PLAN.md`. 0268efdd exists.
- L11 [broken-link] Same deleted target as line 5.
  - quote: `C5 to C10 (`ADAPTIVE_READERS_PLAN.md`)`
  - evidence: Deleted in 89bd8f23.
- L9 [status-stale] The '(planned)' labels on lines 126-129 are wrong, and were already wrong when they were added in 3ee33730. Each of those tests was written, under a new name, in dce78ba0 or 310eb178 (2026-11-25). Only line 131's cross-lane comparison is still unwritten.
  - quote: `The tests it names as moving to the driver are labelled (planned) where they are not written.`
  - evidence: a_refused_folder_between_two_others... -> crates/driver/tests/headless.rs:161 a_folder_the_scan_cannot_walk_is_kept_by_the_ledger_and_the_others_still_scan (dce78ba0). gallery_remove_takes_the_folders_kept_notices -> headless.rs:236 a_removed_folder_takes_its_kept_notices_and_the_others_stay (dce78ba0). a_missing_catalog_folder_is_refused... -> crates/driver/tests/pins.rs:57 a_missing_home_is_refused_unless_it_is_created (dce78ba0). gallery_write_returns_when_the_writer_ends -> crates/driver/tests/writer_fault.rs:20 a_writer_that_ends_ends_the_write_run_with_the_changes_still_queued (310eb178). the_write_command_closes_its_cache_and_returns -> headless.rs:309 a_write_run_returns_with_its_catalog_and_cache_closed (310eb178). The '(planned)' labels were added in 3ee33730 (git log -S'(planned)').
- L126 [status-stale] These four bullets are written, not planned. Each shipped under another name.
  - quote: ``a_refused_folder_between_two_others_does_not_stop_the_scan` (planned)`
  - evidence: Lines 126-129 map to crates/driver/tests/headless.rs:161 and :236, pins.rs:57, writer_fault.rs:20 and headless.rs:309. writer_fault.rs is #![cfg(feature = "fault")] and uses Writer::start_with_fault via Setup::writer_fault.
- L130 [status-stale] This was done but is still written as a to-do. The refusal is tested in pg-library. The driver's add-over-an-unfinished-removal path is tested separately.
  - quote: `Before deleting them, confirm that the app's `add_folder` refuses a folder under a pending removal, and keep or add a test of that.`
  - evidence: crates/library/tests/writeback.rs:1335 an_add_over_a_pending_removal_is_refused_until_the_removal_finishes asserts AddError::Catalog(RemovalPending) (also :1380). crates/driver/tests/headless.rs:190 a_folder_added_over_an_unfinished_removal_finishes_the_removal_first. crates/driver/src/lib.rs:251-271 maps the refusal to Error::RemovalPending / RemovalKept.
- L131 [status-stale] What shipped is a one-lane test, `two_roots_on_one_volume_are_scanned_and_imported_together`: two roots on one volume are both scanned and imported. It does not compare two lanes against one lane, so the comparison is still unwritten. The doc does not mention the test that does exist.
  - quote: `**`two_roots_scan_import_and_thumbs_agree_with_and_without_serial`** (planned) becomes a test that two roots on two lanes give the same catalog as the same roots in one lane.`
  - evidence: crates/driver/tests/headless.rs:215-233 (dce78ba0) only asserts files == 4, analyzed == 4 and roots == 2 on one volume.
- L36 [contradiction] Something in the repo did use one of them: the eval's border trimming needed the detector. The same day, `pg-driver borders` was added, a home-less border detector over a pipe that eval/imgload.py (embed.py --trim) runs. The decision text and the 'Delete' framing do not mention this replacement.
  - quote: `**Delete the eval commands:** `borders` with paths, `--csv`, `--stdin` and `--import-review`, and `dups`. Nothing in the repo uses them or plans to use them.`
  - evidence: crates/driver/src/borders.rs:1-2 ("The border detector over a pipe, for the eval (`eval/imgload.py`, `embed.py --trim`)"), added in 360f5968 (2026-11-25). crates/driver/src/main.rs:134-136 Command::Borders. eval/imgload.py:44-81 runs `pg-driver borders`.
- L37 [wrong-behavior] Memory no longer comes from the governor. Every memory cap was later removed. `pg_jobs::governor` now shares only CPU permits, and reader counts come from the per-lane tuner.
  - quote: `Counts and memory come from the governor and the controller.`
  - evidence: crates/jobs/src/governor.rs:1-3: "What a run's lanes share: the CPU, as permits ... Memory is not shared out: a pass holds what its files in flight take (no cap, by decision; `pipeline`)." docs/plans/STORAGE_AND_CLEANUPS_PLAN.md:11 records that the caps were removed.
- L47 [wrong-behavior] As built, `Headless` returns a run's elapsed `Duration` and a `Status` (counts, roots, removals, folder_failures, upgrade steps due). It also exposes the tuner's decisions through `lane_readers()`, because Part C has landed. It returns no round counts or per-lane times.
  - quote: `returns typed results: counts, rounds, per-lane times, failures, and once Part C lands, the tuner's decisions.`
  - evidence: crates/driver/src/lib.rs:77-89 (Status), :291 (run -> `Result<Duration>`), :372-381 (lane_readers).
- L53 [missing-symbol] `run_until_quiescent` was never added: the driver's own `Headless::wait_quiet` does the wait. Also, `Config` carries a `StartConfig` that holds the `RunnerConfig` plus `writer`, not the `RunnerConfig` directly.
  - quote: `Add a typed `RunnerConfig` (below), carried by `Config`. Add `LibraryService` pass-throughs: `quiescent`, `set_passes` and `run_until_quiescent`.`
  - evidence: git grep run_until_quiescent matches only this doc. crates/app/src/library.rs:496 set_passes and :505 quiescent on LibraryService. crates/app/src/library.rs:52-75 StartConfig { runner: RunnerConfig, writer }. crates/driver/src/lib.rs:197-211 Config { start: StartConfig { runner, writer } }, :391 wait_quiet.
- L54 [wrong-value] The writer flag is not on `RunnerConfig`. It shipped as `pg_app::StartConfig.writer`, which defaults to true (the app runs the writer). The driver's `Setup.writer` defaults to false, and only `pg-driver write` sets it.
  - quote: ``RunnerConfig.writer` defaults to `false` for `pg-dev`, and only `pg-dev write` starts one.`
  - evidence: crates/library/src/runner.rs:42-56 RunnerConfig has pin_readers, pin_workers, passes, profiles and on_tuning, with no writer. crates/app/src/library.rs:61 `pub writer: bool`, :70-73 Default writer: true. crates/driver/src/lib.rs:43-44 and :64 Setup.writer false. crates/driver/src/main.rs:355 `setup.writer = true` for Write.
- L58 [wrong-behavior] As built, `Runner::start` keeps its positional handle arguments (catalog_path, thumbs, heights, features, changes, notices, mounts) and adds one `config: RunnerConfig`. Only the settings moved into the config. The listed fields also differ: there is no `writer` (it is in StartConfig), and `profiles` and `on_tuning` were added. The same 'in place of positional arguments' wording is on line 169.
  - quote: ``Runner::start` takes six positional arguments today (`crates/library/src/runner.rs:43-56`). Replace them with a typed config holding:`
  - evidence: crates/library/src/runner.rs:107-117 (#[expect(clippy::too_many_arguments)] start(catalog_path, thumbs, heights, features, changes, notices, mounts, config)). runner.rs:38-40: "The handles the job shares ... are arguments of [`Runner::start`], not settings." runner.rs:42-56 fields.
- L63 [wrong-behavior] `RunnerConfig` has no `writer` field. It never had one (dce78ba0's RunnerConfig had only pin_readers, pin_workers and passes). The flag lives on `pg_app::StartConfig`.
  - quote: `- `writer: bool``
  - evidence: git show dce78ba0:crates/library/src/runner.rs lines 39-47. Today: crates/library/src/runner.rs:42-56. crates/app/src/library.rs:61.
- L65 [status-stale] Part C has landed and been closed. A pin now selects `Readers::Fixed` (dce78ba0 already said "a pinned run uses Readers::Fixed"). The text reads as if this were still pending.
  - quote: `Until Part C lands, `pin_readers` sets `Options.readers` directly, which is still a plain count. From phase C9 it selects `Readers::Fixed(n)` instead.`
  - evidence: crates/library/src/shared.rs:319-322 pinned_options -> `Options::sized(Readers::Fixed(readers), workers, Priority::BelowNormal)`. Plan closed in 89bd8f23.
- L71 [wrong-behavior] As built, the signature takes a `PassMask` and a timeout, and the pass enum is `PassKind`.
  - quote: ``Headless::run(&[Pass::Thumbs, Pass::Placeholders])` then runs those passes in the real round and skips the rest.`
  - evidence: crates/driver/src/lib.rs:291 `pub fn run(&self, passes: PassMask, timeout: Duration) -> Result<Duration>`. crates/library/src/mask.rs:10 `pub enum PassKind`. main.rs:517 `PassMask::only(&kinds)`.
- L77 [wrong-value] The body and the line anchors have moved. `idle()` is now at runner.rs:284-286 and reads `lane.inner.ctl.in_round()`. Also, `idle()` has no non-test caller left ('stays for its current caller', line 86): only park_tests and library/tests/lanes.rs call it.
  - quote: `It is `all(!lane.inner.is_active())` (`runner.rs:185-187`), and `is_active` is only the round flag (`inner.rs:69`).`
  - evidence: crates/library/src/runner.rs:284-286 `self.lanes.all().iter().all(|lane| !lane.inner.ctl.in_round())`. Callers: crates/library/src/park_tests.rs:415,447,505,601,694,697 and crates/library/tests/lanes.rs:164 only.
- L92 [wrong-behavior] `--perf FILE` no longer exists. It was removed with pg-perf in 094bc085, and a run's log now goes to `<home>/logs/`, read by `pg-driver log ...`. A global `--log-filter` was added.
  - quote: ``run --home H [--create] [--add F...] [--height N]... [--passes ...] [--pin-readers N] [--pin-workers N] [--timeout S] [--perf FILE]`.`
  - evidence: crates/driver/src/main.rs:65-90 (Run has no perf arg) and :54-57 (log_filter). 094bc085 diff removes `perf: Option<PathBuf>` and `with_perf`.
- L96 [missing-symbol] The `perf` subcommand was removed in 094bc085 and replaced by `log open|summary|tail`. The current command set is run, status, remove, write, log (open, summary, tail, steps, units, windows, trace), borders and sample. `status`, `remove` and `write` also take `--home`/`--create`, and `remove` takes the folder path as a positional argument plus `--timeout`.
  - quote: `- `perf FILE``
  - evidence: crates/driver/src/main.rs:62-156 (Command) and :159-243 (LogCommand). The 094bc085 message: "`pg-driver log summary|open|tail` replace them".
- L98 [missing-path] `PG_PERF_LOG` no longer exists, and crates/desktop/src/trace.rs is not in the tree. Logging is the tracing pipeline (pg-log, pg-span): each process writes a run file under its home's `logs/`.
  - quote: ``PG_PERF_LOG` is opened and summarized as the CLI does today (`crates/cli/src/lib.rs:107-139`). The app already opens it at `crates/desktop/src/trace.rs:47`.`
  - evidence: git ls-files crates/desktop/src/trace.rs returns nothing. git grep PG_PERF_LOG matches only docs. 094bc085 removed PG_PERF_LOG and pg-perf. crates/driver/src/main.rs:2-3, :395-403.
- L100 [wrong-behavior] There is no default home. `--home` is required on every home command, and a missing home is refused unless `--create` is given. The isolation comes from `Layout::in_home(--home)`, which reads nothing from the environment.
  - quote: `Runs default to an isolated home (`Layout::in_home` under a work folder), so a sweep or a test never writes the real profile or catalog.`
  - evidence: crates/driver/src/main.rs:66-68 (`#[arg(long)] home: PathBuf`, required), :92-98, :101-107, :118-124. crates/driver/src/lib.rs:5-6, :177-186.
- L115 [wrong-value] As built, the pass names are `scans`, `import`, `thumbs`, `placeholders`, `hashes`, `pairing` and `borders`, and `scan` is refused. compare_shots.py's actual sequence also differs: the first run includes hashes and pairing, and the thumbnail runs include placeholders.
  - quote: `- `pg-dev run --passes scan,import``
  - evidence: crates/driver/src/main.rs:506-514 ("scans" ... other => bail!). tools/compare_shots.py:335-338: `--add <root> --passes scans,import,hashes,pairing`; `--height 120 --passes thumbs,placeholders`; `--height 220 --passes thumbs,placeholders`; `--passes borders`.
- L150 [renamed-or-moved] The file is `Justfile` (capital J) in git. Lines 151 and 192 say `justfile` too. `linux-gallery` was replaced by `linux-driver` (Justfile:278), and `tools/linux.py`'s `gallery()` was replaced by `driver()` (linux.py:473).
  - quote: `and `justfile:227-230` (`linux-gallery`).`
  - evidence: git ls-files lists `Justfile`. Justfile:278 `linux-driver out:`. tools/linux.py:473 `def driver(out):`.
- L141 [stale-commit-or-date] Phase A2 has run, so the removal list's line anchors (lines 141-165) point at pre-A2 text and no longer resolve. Examples: BOUNDED_MEMORY_PLAN.md line 73 is now row 1.4.8 and section 4.8 is at line 274. The SECURITY_FLOW_REVIEW findings are SEC-039 and following at ~700-738. DECODE_ONCE_PLAN.md's flags line is 1136. HEAP_PROFILE.md's recipe is lines 17-20. test_ci_files.py's ANYHOW_PERMANENT is at :582 and is `{"driver"}`.
  - quote: ``lanes::{Group, groups, command_groups, run_each}` (`lanes.rs:73-180`).`
  - evidence: docs/plans/BOUNDED_MEMORY_PLAN.md:73 and :274. docs/plans/SECURITY_FLOW_REVIEW.md:700-707 (SEC-039, Status: closed by the removal). docs/plans/DECODE_ONCE_PLAN.md:1136. tools/test_ci_files.py:582. git grep for run_each/command_groups/add_folder_finishing finds no code.
- L161 [status-stale] Phase A2 has shipped, but PROFILING.md was not fully rewritten. Its dhat recipe still runs the removed CLI (`gallery.exe import --workers 1`), and its notes still refer to `--workers 1` and `gallery import`. HEAP_PROFILE.md, IO.md and START_PROFILE.md carry 'command line is gone' notes. The doc never says which A2 doc items are done.
  - quote: `- `docs/reference/IO.md`, `PROFILING.md`, `HEAP_PROFILE.md` (the recipe at `:17` uses `--readers 1 --workers 1`, which is rewritten), `START_PROFILE.md`, `STORAGE.md`, and any other plan or reference that names `gallery import`, `scan` or `thumbs`.`
  - evidence: docs/reference/PROFILING.md:37 `target/dhat/gallery.exe import --workers 1`, :47 `--workers 1`, :54 `gallery import`. docs/reference/HEAP_PROFILE.md:3-4 and :17-20 use pg-driver.
- L169 [wrong-behavior] Neither start function had its positional arguments replaced. `Runner::start` keeps seven positional handles plus `config: RunnerConfig`, and `Library::start` keeps six plus `start: StartConfig`. The phase list also names `perf` among the driver's commands, and `perf` was removed later (094bc085).
  - quote: `Add `RunnerConfig` in place of `Runner::start`'s positional arguments and `Library::start`'s.`
  - evidence: crates/library/src/runner.rs:108-117. crates/app/src/library.rs:165-173.
- L174 [wrong-behavior] Under the shipped name `pg-driver`, the pass-filter unit tests and one `quiescent()` test live in pg-library, not in the driver. The driver's writer-fault test runs only with `--features fault`, which `just test` passes.
  - quote: ``cargo test -p pg-dev --locked` (Qt-free): driver tests, `quiescent()` tests and pass-filter tests.`
  - evidence: crates/library/src/mask.rs has 3 #[test]. crates/library/src/park_tests.rs:484-486 tests runner.quiescent(). crates/driver/tests/writer_fault.rs:1-4 `#![cfg(feature = "fault")]`. Justfile test recipe: `cargo test --workspace --locked --features pg-driver/fault`.
- L183 [status-stale] Three of the four risks are resolved. The tools were migrated: compare_shots, bench_data and scan_timing run pg-driver, and linux.py builds `driver()`. `Config`/`App::open` are Qt-free in practice, because pg-driver builds and runs with no Qt dependency and is built in the Linux container. `cli.ftl` is gone. Only the quiescent-coverage risk remains as written.
  - quote: `The search found `callgraph`, `lint_qml.py`, `linux.py`, `make_icon.py` and `qmltest.py`, which must be checked.`
  - evidence: tools/compare_shots.py:177-188 and :335-338. tools/profiling/bench_data.py:23-25. tools/profiling/scan_timing.py:12. tools/linux.py:473-482. crates/driver/Cargo.toml (no Qt crates; comment "Qt-free, as the app's service is"). crates/wording/locales/en has only text.ftl and ui.ftl.
- L189 [renamed-or-moved] The naming note covers this, but the critical-files list is the one place a reader looks up paths. It also says `justfile` for `Justfile`, and lists `crates/cli/` (removed).
  - quote: `- `crates/dev/` (new): `pg_dev` (`Headless`) and `pg-dev`.`
  - evidence: git ls-files crates/driver/ (Cargo.toml, src/lib.rs, src/main.rs, src/borders.rs, tests/*). git ls-files Justfile.

**Owner decisions:**

- {"line":1,"question":"Should this plan get a Status table recording phases A1 and A2 as done (dce78ba0, with follow-ups 360f5968 and 310eb178), or be closed and deleted the way the adaptive readers plan was (89bd8f23)?","context":"The doc has no status section. Only the naming note ('added when it shipped') says it shipped, so the Context, Decisions and Removal sections read in the present tense as if the CLI still existed. Memory rule feedback_status_in_plan says a plan's status is its own Status table."}
- {"line":170,"quote":"This phase waits until the `compare_shots` catalog diff passes.","question":"Was the per-table row-count catalog diff between the old `gallery` sequence and the `pg-driver` runs ever recorded? If so, where are the counts? If not, should the plan record it as skipped?","context":"dce78ba0 landed A1 and A2 in one commit. Its message and 310eb178's ('shots --self pass') do not mention the catalog diff or the 'Record those counts once, from the old binary' step (line 177). The shipped compare_shots sequence also differs from the plan (it adds hashes, pairing and placeholders), so a diff against the old sequence would not be like-for-like."}
- {"line":131,"question":"Is the two-lanes-against-one-lane catalog comparison still wanted, or does the one-lane test `two_roots_on_one_volume_are_scanned_and_imported_together` replace it?","context":"The plan's replacement for the `--serial` test compares two lanes against one. What shipped tests only two roots on one volume. crates/library/tests/lanes.rs exists and was named as an option."}

## FIRST_IMPORT_FOLLOWUPS_PLAN.md 1-517

agent a31835b1ddb409894

**Summary:** Lines 1-517 are largely current. Almost every code citation checks out at HEAD, because the only code changed since 856bea70 is the three V5 driver files. The stale items: the \"Nothing here is started\" status and V5's missing commit (V5 was committed in 96717839), wrong or inconsistent line numbers into crates/log/src/pipeline/trace.rs (O6, O12, O13) and \"V5's working tree\" in O2, V3's incomplete list of the crates 856bea70 changed, and a few small wording or value errors (W2's WHEN and 5.3 s, C13's error.rs path, L10, G1, R2).

- L15 [status-stale] V5 is marked "Built 2026-12-10" in this same plan, and its code was committed after the plan was written, so the statement that nothing is started is no longer true.
  - quote: `Nothing here is started.`
  - evidence: git log: 96717839 "Driver: log windows and log trace --course show a run over time" (2026-12-10 20:49, after afd26f42 which added this plan); line 184 V5 State "Built 2026-12-10".
- L3 [stale-commit-or-date] The doc was amended in 96717839 (the intro's "committed after it", the V5 row marked Built, the Order's V5 item dropped), and its driver-file citations are to that commit's tree. The header names only 856bea70.
  - quote: `> Record: content as of commit `856bea70`, 2026-12-10.`
  - evidence: `git show 96717839 -- docs/plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md` changes lines 18-19, 28 and the V5 row; `git diff --stat 856bea70 HEAD` shows only crates/driver/src/main.rs, crates/log/src/pipeline/reports.rs and crates/log/src/pipeline/trace.rs changed in code.
- L184 [other] The row is marked Built, but its Evidence names no commit. The plan's own rule (line 73) says a row changes state only when its evidence, such as a commit, is recorded in the row. The commit exists.
  - quote: `| V5 | Commit the driver's `log windows` and `log trace --course`, with the course's mean over every listing | Built 2026-12-10 | `pg-driver log windows` (one row per snapshot)`
  - evidence: 96717839 adds crates/driver/src/main.rs (`LogCommand::Windows` :202, `course` :241), reports.rs:435 `the_windows_report_gives_each_window_its_rate_tallies_gauges_and_waits`, trace.rs:1107 and :1134 for the two course tests, and WORKER_LISTINGS (:573) and VALUE_NOT_A_COUNT (:587).
- L150 [stale-commit-or-date] V5's working tree has since been committed. The line is :179 at commit 96717839, which is now HEAD.
  - quote: ``log steps` labels the CPU "sampled" (`crates/log/src/pipeline/reports.rs:177` at `856bea70`, `:179` in V5's working tree)`
  - evidence: `git grep -n sampled HEAD -- crates/log/src/pipeline/reports.rs` gives :179, and at 856bea70 it gives :177. 96717839 committed reports.rs.
- L154 [wrong-value] The test is not at :1094 in either tree. It is at :987 at 856bea70 and at :1176 at HEAD (96717839). At HEAD, :1094 is inside the summary test.
  - quote: `and its test `a_file_cut_short_reads_up_to_its_last_whole_block_and_another_version_is_refused`, `:1094`)`
  - evidence: `git grep -n a_file_cut_short_reads 856bea70 HEAD -- crates/log/src/pipeline/trace.rs` gives 856bea70:987 and HEAD:1176.
- L159 [wrong-value] The cited lines are not that test in either tree. `a_unit_filter_follows_its_links` is at :927-941 at 856bea70 (its identity query at :930-933) and at :1057 at HEAD. At 856bea70, :949-950 is in `a_summary_counts_and_times_the_records_by_op_and_name`. The synthetic identity unit is made at :862 (856bea70) or :992 (HEAD).
  - quote: `(`a_unit_filter_follows_its_links`, `trace.rs:949-950`)`
  - evidence: `git grep -n "fn a_unit_filter_follows_its_links"` gives 856bea70:927 and HEAD:1057. `git show 856bea70:crates/log/src/pipeline/trace.rs` shows lines 947-950 as `#[test] fn a_summary_counts_and_times…`.
- L160 [contradiction] The intro (lines 18-19) says the driver's V5 files are cited after 856bea70. These trace.rs lines match 856bea70, though, and V5 shifted them by 18 lines at HEAD. The same applies to `:659` and `:616-619` later in the row.
  - quote: `Counted per event (`crates/log/src/pipeline/trace.rs:651-654`) under "folders offered" (`:686`).`
  - evidence: At 856bea70: offers counted at :651-654, the "folders offered" format at :686, flights.remove at :659, LookAhead doc at :616-619. At HEAD: :669-672, :704, :677, :634-637 (`git grep -n "folders offered\|flights" HEAD -- crates/log/src/pipeline/trace.rs`).
- L182 [wrong-value] The list leaves out three crates the commit also changed: `app`, `bench` and `driver`.
  - quote: ``856bea70` changed `desktop`, `desktop-gallery`, `desktop-core`, `desktop-shared`, `catalog`, `scan`, `span`, `log`, `jobs` and `library``
  - evidence: `git show --stat 856bea70` lists crates/app/src/{app.rs,catalogs.rs,library.rs,mount_watch.rs}, crates/bench/examples/first_import_probe.rs and crates/driver/src/main.rs.
- L95 [wrong-behavior] Today's `links_file_inserted` has no WHEN clause. The `new.missing = 0` test sits in each UPDATE's WHERE. The proposed v5 moves it into a WHEN, which this wording hides.
  - quote: `(the `WHEN` as today: a missing link's insert changes nothing)`
  - evidence: crates/catalog/src/migrations/v4_link_triggers_unsorted.sql:15-25: `CREATE TRIGGER links_file_inserted AFTER INSERT ON links BEGIN UPDATE … WHERE … AND new.missing = 0; UPDATE … WHERE id = new.file_id AND new.missing = 0 …`. No WHEN (baseline.sql:776 is the same).
- L95 [contradiction] The cited source gives the triggers' share as 3.8–5.2 s, not 3.8–5.3 s. FAST_FIRST_IMPORT_PLAN says 3.8–5.2 s in the table at :481, in R4 (:46) and in D8 (:812).
  - quote: `the four INSERT triggers 3.8–5.3 s of a 19.8–21.1 s 1M walk (`:479-482`)`
  - evidence: docs/plans/FAST_FIRST_IMPORT_PLAN.md:481 "New, `notrig` (M7) | 16.0, 15.8, 16.0 | the triggers: 3.8–5.2 s"; :46 "the triggers are 3.8–5.2 s of a 1M walk of 20–21 s".
- L124 [missing-path] The bare `error.rs` follows a library cite, but crates/library/src/error.rs does not exist. The conversion that turns a catalog busy into `ScanError::Failed` is in the scan crate.
  - quote: `A SQLite busy at `begin_scan` is `Failed` (`crates/library/src/passes.rs:356-360`, `error.rs:146-149`), not `Busy``
  - evidence: Glob crates/library/src/error.rs: no file. crates/scan/src/error.rs:146-149 is `impl From<pg_catalog::Error> for ScanError`, which leads to `ScanError::Failed` (:141-142). crates/scan/src/run.rs:189-196 maps only `ScanBusy` to `Busy`.
- L87 [wrong-value] The repo does use the IOCTL: eval/bench_hdd.py calls it on files (the LCN order behind docs/reference/IO.md). Nothing in `crates` uses it, and nothing uses it on a directory index.
  - quote: `Whether `FSCTL_GET_RETRIEVAL_POINTERS` answers on `dir:$I30:$INDEX_ALLOCATION` unelevated is untested (nothing in the code uses it)`
  - evidence: eval/bench_hdd.py:10, :76 (`FSCTL_GET_RETRIEVAL_POINTERS = 0x00090073`), :96. `git grep -i RETRIEVAL_POINTERS -- crates` finds nothing.
- L139 [other] A third doc makes the same stale claim and is not listed, so "Fix the two stale docs" in Next leaves it behind.
  - quote: `Docs: `crates/span/src/gauge.rs:1` and `crates/span/src/lib.rs:10` say gauges are read "on each snapshot" (stale)`
  - evidence: crates/library/src/runner.rs:432: "Registers the gauges the watchdog reads on each snapshot". driver.rs:264 reads gauges every tick.
- L133 [wrong-behavior] §8 is a design that is not built. It says itself that the stop rule is not what the code does today, and `full_read` is always None. "Already queues" reads as current behaviour. The same wording is at line 498.
  - quote: ``NTFS_MFT_SCAN_PLAN.md` §8 (`:1126-1129`) already queues work-adding requests behind a full read.`
  - evidence: docs/plans/NTFS_MFT_SCAN_PLAN.md:1126: "A full read isn't interrupted by unrelated work (not built, and the stop rule below is not what the code does today)". crates/library/src/inner.rs:98-100: full_read is "Always `None` until the MFT plan's full read sets it".

**Owner decisions:**

- {"line":18,"question":"From here on, should the citations into the driver's V5 files (crates/log/src/pipeline/trace.rs and reports.rs) be at 856bea70 or at 96717839?","context":"The intro says those files are cited after 856bea70. O2 gives both commits, O13 uses 856bea70's lines, O6 and O12 cite lines that match neither commit, and reports.rs:153 (O2's Next) is HEAD's. One convention makes all the fixes consistent."}

## GUI_THREAD_PLAN.md 1-431

agent ac6e4b4c6b7c202eb

**Summary:** Lines 1-431 are heavily stale. The status and record header predate the point lane, StartReads and in-memory views (3ee33730), the FIFO write gate and begin_marks (8689275a), and the desktop split into area crates (1aa9ab10). Most code cites in Design, Opening and Startup point at moved files or removed behaviour: the thumbcache attach, anyhow errors, the set_mark pre-read, process::exit, Runner::folder_removed, the statement cache that is already raised, and the bounded thumbcache lock.

- L3 [stale-commit-or-date] The header vouches for content as of 3ee33730, but the doc itself was edited twice after it, and the code it cites has been reworked since (the desktop crate split, the write gate, the marks moved to upgrade::begin_marks, the prepare moved to open.rs).
  - quote: `> Record: content as of commit `3ee33730`, 2026-11-28.`
  - evidence: git log -- docs/plans/GUI_THREAD_PLAN.md: 7df27365 (2026-12-04, the preparer's-lock row and an Open entry) and 856bea70 (2026-12-10, 'Dispatch stalls named'). Code changes after 3ee33730: 1aa9ab10 (2026-12-05, desktop split into area crates), 8689275a (2026-12-01, FIFO write gate in crates/catalog/src/transaction.rs, upgrade::begin_marks).
- L5 [status-stale] Parts of the plan's design are already in the code: the point lane, the start reads made off the window, and the saved views held in memory. The doc's own Open section also records a GUI-thread change built on 2026-12-09.
  - quote: `Status (2026-11-14): a plan, not started. It has changed no product code.`
  - evidence: crates/app/src/point.rs was added in 3ee33730 ('a point lane for the window's reads'): it serves file_path, stamp_of, find_by_stamp, roots, entries and removals. crates/app/src/app.rs:42-51 and :199-207 hold StartReads, read on the point lane in App::open. crates/app/src/views.rs:1-7 holds the saved views in memory. Doc line 1530 reads 'Dispatch stalls named (built 2026-12-09, outside the Parts)'.
- L14 [broken-link] NOTIFICATIONS_PLAN.md no longer has an item C2. It is now a ledger of N-xx rows and decisions D1 to D12.
  - quote: `Seeded by [NOTIFICATIONS_PLAN.md](NOTIFICATIONS_PLAN.md) (item C2).`
  - evidence: grep 'C2' docs/plans/NOTIFICATIONS_PLAN.md returns nothing. git log -S'C2' -- docs/plans/NOTIFICATIONS_PLAN.md shows the last change at b5797ccf (2026-11-14, 'the open items fixed').
- L33 [renamed-or-moved] The desktop crate was split into area crates. Most of the files a crate-less path names (controller.rs, app.rs, library.rs, gallery/, settings.rs, notices.rs, folders.rs, filters.rs, panic_log.rs, alert.rs) are no longer under crates/desktop/src.
  - quote: ``:136`) is the file last named, and in the [Inventory](#inventory) a path with no crate is under `crates/desktop/src`.`
  - evidence: 1aa9ab10 (2026-12-05) 'Split the desktop app into area crates'. crates/desktop/src now holds only lib.rs, shell.rs, test_hooks.rs and bridges/. The rest moved to crates/desktop-core, -shared, -gallery, -library, -search and -media.
- L34 [renamed-or-moved] A grep of crates/desktop/src alone no longer finds most app::get() sites, because they are now in the desktop-* crates.
  - quote: `The site lists come from grepping `crates/desktop/src` for `app::get()` and from reading the call graph.`
  - evidence: app::get() call sites now include crates/desktop-library/src/notices.rs:403, crates/desktop-library/src/folders.rs:151, crates/desktop-shared/src/settings.rs:26 and crates/desktop-shared/src/controller.rs:45.
- L52 [wrong-behavior] The busy timeout is not part of SETTINGS. apply_settings sets it separately (pg_dbfile::BUSY_TIMEOUT). Inside the process, a write also waits first at the file's FIFO write gate (up to BUSY_TIMEOUT), and a thread with a Patience retries past the timeout.
  - quote: `- **Writes wait on the write lock, up to the 5 s busy timeout** (`schema::SETTINGS`). A rating made during a 7 s hold`
  - evidence: crates/catalog/src/schema.rs:132-135 says 'The busy timeout is not in this batch: apply_settings sets it first'; :156-160 is apply_settings. crates/dbfile/src/lock.rs:14 has BUSY_TIMEOUT = 5 s. crates/catalog/src/transaction.rs:141-189 has take_turn/gate_patient, and :42-90 has Patience and keep_waiting.
- L58 [wrong-value] The automatic checkpoint is turned off with pg_dbfile::set_wal_autocheckpoint(conn, 0), a WAL hook, not with the pragma. The code says outright that the pragma is not used.
  - quote: `default). That is off now (`wal_autocheckpoint = 0`, Part 2b). Once, with the library idle, a turn took 737 ms.`
  - evidence: crates/catalog/src/schema.rs:141-145: 'Not `PRAGMA wal_autocheckpoint = 0`: that pragma is a WAL callback too, and would remove the hook that counts those frames.' The call is at schema.rs:159.
- L61 [wrong-behavior] Two parts are out of date. In-process writers now take FIFO turns at a per-file write gate before SQLite's lock, so they no longer only meet on the lock. And the set of writers has changed: the job is now lanes (one per drive), a coordinator, crop, removal and upgrade threads, and the GUI's edits run on the 'window-writes' worker thread, not on the Qt thread.
  - quote: `lock with a timeout. Today those are the job (scan, import, borders, thumbs), the write-back, the inbox and the GUI's`
  - evidence: crates/catalog/src/transaction.rs:94-189 (GATES, take_turn; 8689275a, BOUNDED_MEMORY_PLAN 1.4.1 'Built'). The job's connections are opened in crates/library/src/lane.rs:334 and in coordinator.rs at :820 (Coordinator), :1451 (Crop), :1757 (Upgrade) and :2035 (Removal). crates/desktop-core/src/worker.rs:1-6 (window-writes) is called from crates/desktop-gallery/src/gallery/edits.rs:36 and from shell.rs:183/:571/:799.
- L66 [renamed-or-moved] The cited lines have drifted. The shared hold's retry is now lock_with_retries at :47-62 and Live::shared at :76-83. with_catalog is at catalogs.rs:67-78, not :38-43.
  - quote: `holds it (`crates/dbfile/src/lock.rs:55-65`), and `Catalogs::with_catalog` opens a connection on the caller when the`
  - evidence: crates/dbfile/src/lock.rs:47-62, :76-83. crates/app/src/catalogs.rs:70-78.
- L113 [wrong-value] The catalog's allowed dependencies have changed. log is no longer one of them, and span, spill and sqlite have been added.
  - quote: `By crate. `pg-catalog` may depend only on `dbfile`, `log`, `model`, `platform` and `query` (`tools/crate-layers.txt`),`
  - evidence: tools/crate-layers.txt: 'catalog: dbfile model platform query span spill sqlite'.
- L124 [status-stale] The point lane already exists. It also serves entries and removals. Its connection is opened as Role::Pool, which is writable, not a read connection, and it is opened on the lane's thread when the lane starts.
  - quote: `A FIFO executor with its own thread and read connection, opened at startup. It serves `file_path`, `stamp_of`, `find_by_stamp` and roots, and details and entry once Part 3 moves them.`
  - evidence: crates/app/src/point.rs, added in 3ee33730: Point::start :132, file_path :207, stamp_of :220, find_by_stamp :225, roots :230, entries :237, removals :252. The connection is opened at :118 with Catalog::open_for(.., Role::Pool, "app.point"). Role::Pool.writes() is true (crates/catalog/src/role.rs:88-90).
- L125 [wrong-behavior] The Reader's connection is already read-only, and the replace-and-cancel logic is in Session::submit, not at :209-238 (now the run loop).
  - quote: `The existing `Reader`, unchanged in behaviour (`crates/app/src/reader.rs:209-238`: the newest request per Reader session and kind replaces the waiting one and cancels the running one). Its connection becomes a read connection.`
  - evidence: crates/app/src/reader.rs:218 opens the connection with Role::Grid. Role::Grid.writes() is false, so it opens with SQLITE_OPEN_READ_ONLY (crates/catalog/src/open.rs:106; role.rs:88-90). Session::submit is at reader.rs:256-304, with the cancel at :300-302.
- L132 [renamed-or-moved] Catalog::close is now at core.rs:61-63. It runs the truncate through transaction::checkpoint_truncate_by.
  - quote: ``wal_checkpoint(TRUNCATE)` (`crates/catalog/src/core.rs:52-53`)`
  - evidence: crates/catalog/src/core.rs:61-63; crates/catalog/src/transaction.rs:212-217.
- L133 [renamed-or-moved] The job's connections are no longer opened in runner.rs. Each lane and each coordinator job opens its own. The other three cites have drifted.
  - quote: `(`runner.rs:349`, `crates/writeback/src/lib.rs:303`, `crates/app/src/inbox.rs:742`, `reader.rs:152`)`
  - evidence: crates/library/src/lane.rs:334; coordinator.rs:820/:1451/:1757/:2035; crates/writeback/src/lib.rs:354-357; crates/app/src/inbox.rs:984; crates/app/src/reader.rs:218.
- L136 [wrong-behavior] The thumbnail cache no longer attaches the catalog. The catalog's reads and the cache's each run on their owner's connection. The exception this paragraph describes is gone.
  - quote: `**One connection the `Database` does not own.** The thumbnail cache opens its own SQLite file and attaches the catalog`
  - evidence: There is no ATTACH in crates/thumbcache/src or crates/thumbs/src (git grep). crates/thumbs/src/pending.rs:15-16: 'No file is attached to the other: the catalog's reads and the cache's are each on its owner's connection'. pending.rs:377 opens the catalog with Catalog::open_for(.., Role::Pool, "thumbs.pending"). The ATTACH in thumbcache/src/reader.rs was removed by 3ee33730.
- L147 [renamed-or-moved] The transaction type is now Tx in tx.rs, not in core.rs.
  - quote: ``store_analysis` does with `IS_CURRENT`. The transaction type has only writers today (`core.rs:209-237`); it gains the`
  - evidence: crates/catalog/src/tx.rs:25-99 (Tx: scan_writer, ledger_writer, analysis_writer, placeholder_writer, borders_writer, pairs_writer, commit). The core.rs header says 'its transaction `Tx` in `tx`'.
- L149 [wrong-behavior] Three problems. set_mark is now test-only: the preparation's marks are one transaction in upgrade::begin_marks, which does no pre-read on the connection. replace_notices is in crates/catalog/src/inbox.rs, but by the doc's short-path rule 'inbox.rs' means crates/app/src/inbox.rs. clear_failures has moved.
  - quote: `(`clear_failures`, `crates/catalog/src/ledger.rs:117-120`; `replace_notices`, `inbox.rs:97-113`; `set_mark`,`
  - evidence: crates/catalog/src/lifecycle.rs:196-198 has #[cfg(test)] fn set_mark. crates/catalog/src/upgrade.rs:225-248 (begin_marks; 8689275a). crates/catalog/src/inbox.rs:123-138 (replace_notices with its pre-read). crates/catalog/src/ledger.rs:209-213 (clear_failures).
- L155 [renamed-or-moved] The keeper is now held by Catalogs, opened through pg_library::open_catalog with Role::Keeper.
  - quote: `is only the prepared connection held open (`crates/app/src/app.rs:62`).`
  - evidence: crates/app/src/app.rs:163-166 (keeper = pg_library::open_catalog; Catalogs::new); crates/app/src/catalogs.rs:33 (the keeper field); crates/catalog/src/open.rs:418 (role: Role::Keeper).
- L160 [wrong-behavior] The cite has moved. write_transaction now also takes a turn at the file's FIFO write gate before BEGIN IMMEDIATE, and retries busy begins under the thread's Patience. The plan does not mention either.
  - quote: `- Every transaction begins `IMMEDIATE`, as `write_transaction` does today (`crates/catalog/src/transaction.rs:13-16`).`
  - evidence: crates/catalog/src/transaction.rs:287-289 (write_transaction), :299-331 (begin: take_turn, then a loop on TransactionBehavior::Immediate with keep_waiting).
- L184 [wrong-value] The library crates no longer use anyhow. The passes return typed (thiserror) errors.
  - quote: `wherever an error is flattened (Part 1). The passes' closures return `anyhow` errors today`
  - evidence: 389d81f8 (2026-11-22) 'typed errors in every library crate'. anyhow is now only in crates/driver/Cargo.toml. crates/import/src/lib.rs:129-134 has '#[derive(thiserror::Error)] pub enum Error'.
- L199 [renamed-or-moved] The cited lines have drifted. Control::request_stop is at control.rs:351-361 and now sets a per-lane stop or the root's stop. Service::quit is at service.rs:227-231. Inbox::close is at inbox.rs:640-648. checkpoint_within (line 201) is at control.rs:528.
  - quote: ``crates/jobs/src/control.rs:117-121`; the service's quit, `crates/jobs/src/service.rs:111-116`; the inbox's close,`
  - evidence: crates/jobs/src/control.rs:351-366, :528; crates/jobs/src/service.rs:227; crates/app/src/inbox.rs:640.
- L208 [renamed-or-moved] The claim still holds (none of them takes the Waker), but the lines have moved.
  - quote: `Its `process`, `finish_copy` and `keep_turn_in_catalog` do not receive the `Waker` today (`crates/writeback/src/lib.rs:411`, `:579`, `:649`, `:697`)`
  - evidence: crates/writeback/src/lib.rs:698 fn process(&self, catalog, job, exiftool), :949 finish_copy, :1058 keep_turn_in_catalog, :898 copy_and_done.
- L209 [renamed-or-moved] The drain, report_lost and the lazily set deadline have moved.
  - quote: `The drain (`crates/app/src/inbox.rs:79`), which `report_lost` (`inbox.rs:901`) uses too.`
  - evidence: crates/app/src/inbox.rs:1075 (fn drain), :1239 (fn report_lost), :1052 (deadline set when batch.stop), :136 (SHUTDOWN_DRAIN = 5 s).
- L219 [renamed-or-moved] Preemption stops are no longer raised in runner.rs. The coordinator raises them per lane (lane.inner.ctl.request_stop()), and Control now has a per-lane stop plus a root stop.
  - quote: `request raises it (`crates/library/src/runner.rs`, `request_stop`), a round clears it, and its contract is "it commits`
  - evidence: crates/library/src/coordinator.rs:427, :715, :742, :782 and others (lane.inner.ctl.request_stop()). crates/jobs/src/control.rs:155-156 (root_stop) and :351-366. No request_stop call is left in crates/library/src/runner.rs.
- L221 [renamed-or-moved] crates/scan/src/lib.rs is now a 92-line module doc. The scan's batches, mark_missing and finish_scan are in walk.rs and run.rs. The pipeline.rs lines (the file is now 4,330 lines) have drifted as well.
  - quote: `(`crates/jobs/src/pipeline.rs:211`, `:266-268`), the scan's stop batch (`crates/scan/src/lib.rs:580-582`), the thumbs`
  - evidence: wc -l crates/scan/src/lib.rs = 92. The stop batch is write_batch at crates/scan/src/walk.rs:1531; mark_missing is at walk.rs:2370; finish_scan is at run.rs:250.
- L240 [contradiction] pg-catalog forbids unsafe code at the crate root, so an unsafe block cannot be added without removing that lint. #![forbid] cannot be overridden by an inner #[allow]. The plan does not mention this.
  - quote: `one documented `unsafe` block that this plan would add to `pg-catalog` (no `unsafe` exists in that crate today).`
  - evidence: crates/catalog/src/lib.rs:15 has '#![forbid(unsafe_code)]', added in bf0e2ba7 (2026-11-22, 'unsafe code is denied, with a reason per site').
- L242 [renamed-or-moved] scan/src/lib.rs has no line 379; the scan's `&mut Catalog` parameters are in run.rs. The import and borders lines have also drifted.
  - quote: `(`import/src/lib.rs:32`, `borders/src/lib.rs:50`, `scan/src/lib.rs:379`). So the passes hold their read connection as`
  - evidence: crates/scan/src/run.rs:48, :91, :103 ('catalog: &mut Catalog'); crates/import/src/lib.rs:244, :257, :269; crates/borders/src/lib.rs:304, :316.
- L253 [wrong-behavior] panic_log.rs moved to desktop-core, and the process's panic hook is now pg_log's. The desktop only registers a callback (show_box). That callback also skips the box when a second desktop-side marker, RECOVERING (panic_log::recovered), is set. The marker move described here leaves that one out.
  - quote: `(`crates/desktop/src/panic_log.rs:21-33`). The hook runs on the thread that panics, which is the writer's, and`
  - evidence: crates/desktop-core/src/panic_log.rs:16-19 (RECOVERING), :22-27 (recovered), :31-33 (install calls pg_log::pipeline::on_panic(show_box)), :38-46 (show_box checks pg_app::panic_caught() || RECOVERING). crates/log/src/pipeline/panic.rs:23-30 (set_hook).
- L266 [wrong-value] The list of outside callers is out of date. runner.rs no longer calls catch, and the 'six' count is wrong. pg_app::reexport does not exist: panic_caught is in crates/app/src/lib.rs, and its reader is in desktop-core.
  - quote: `repointed in Part 1: two in `crates/app/src/yandex.rs`, one each in `yandex/images.rs`, `reader.rs` and`
  - evidence: git grep 'panics::catch|panic_caught' outside crates/jobs: yandex.rs:566,:733; yandex/images.rs:523,:785,:1040; reader.rs:266,:289; point.rs:152,:158; library/src/lane.rs:259; library/src/coordinator.rs:1555; scan/src/walk.rs:707; render/src/player.rs:75; app/src/lib.rs:52-53 (pg_app::panic_caught); desktop-core/src/panic_log.rs:39. There is no crates/app/src/reexport.rs.
- L271 [status-stale] Every catalog connection's statement cache is already raised to 64, so 'Its capacity is raised' is not a change the writer needs to make.
  - quote: `the ledger, the pairing, the inbox, the roots and the queue, against rusqlite's default of 16`
  - evidence: crates/catalog/src/schema.rs:396-401 (register calls set_prepared_statement_cache_capacity(STATEMENT_CACHE)), :406 (STATEMENT_CACHE = 64). Introduced in 6da7a9ba (2026-11-15).
- L276 [renamed-or-moved] Catalog::prepare is now in open.rs, as Catalog::preparing(...).run() (Prepare::run). Every core.rs line cite in steps 1-6 and in 'Why this order' points at the wrong file.
  - quote: ``Database::open` does what `Catalog::prepare` does today (`crates/catalog/src/core.rs:69-125`), in this order. Steps 1`
  - evidence: crates/catalog/src/open.rs:53-55 (prepare), :201-430 (Prepare::run): take_lock :218, register :257, try_exclusive :243/:296, apply_settings :329/:401, bring_to :354, begin_marks :393, drop(exclusive) and take_shared :407-408. Catalog::open's take_shared is at :105.
- L281 [wrong-behavior] Preparation now writes in more places than the migration and the marks: it builds orphaned deferred indexes (deferred_ddl::build_orphaned), runs vacuum_if_owed, and updates meta.written_by. None of these appears in the steps, so the migration is not 'the one transaction that is not the writer's'. The bring_to cite has also moved.
  - quote: `open, even with nothing to migrate (`crates/catalog/src/schema.rs:410-414`). It is the one transaction that is not the`
  - evidence: crates/catalog/src/open.rs:371-378 (build_orphaned), :387 (vacuum_if_owed), :396-400 (UPDATE meta written_by). crates/catalog/src/schema.rs:189-260 (bring_to; write_transaction at :208).
- L283 [wrong-behavior] register already raises the statement cache. The busy handler would be replaced by apply_settings' busy_timeout call, not by SETTINGS, and prepare runs apply_settings twice (the second time just before the shared hold). The handler therefore has to go in after the last apply_settings.
  - quote: `3. Register the SQL functions on the connection (`core.rs:120`), raise its statement cache, and install the busy handler`
  - evidence: crates/catalog/src/schema.rs:396-401 (register sets the statement cache), :156-160 (apply_settings calls conn.busy_timeout). crates/catalog/src/open.rs:257 (register), :329 and :401 (apply_settings).
- L286 [wrong-behavior] The marks are now a single write transaction, upgrade::begin_marks. The rows' recomputes no longer run during preparation: they start Upgrade steps that the coordinator runs later. There is now one call, not several, and it is short.
  - quote: `5. Make the preparation's marks (`core.rs:115-119`) through the writer, as job-class `write` calls with the open's stop.`
  - evidence: crates/catalog/src/upgrade.rs:225-248 (begin_marks: one write_transaction raising each mark and starting its Step). crates/catalog/src/open.rs:388-394. 8689275a (2026-12-01).
- L292 [wrong-value] The list is incomplete. Other things also take the catalog path or open it themselves: the point lane, the Reader, Catalogs, the thumbs pass's pending read, and the library's lanes and coordinator through Runner.
  - quote: `Everything that takes the catalog's path today takes the `Database`: `Runner::start` (`crates/library/src/runner.rs`),`
  - evidence: crates/app/src/point.rs:132 (Point::start(catalog_path, ..)); crates/app/src/reader.rs:153 and :411 (Reader::start and Reading::start); crates/app/src/catalogs.rs:47 (Catalogs::new(path, keeper, ..)); crates/thumbs/src/lib.rs:369-371 (run takes catalog_path) and pending.rs:377; crates/app/src/inbox.rs:444 (Inbox::start(catalog_path, journal_path)).
- L296 [wrong-behavior] The thumbnail cache no longer attaches the catalog. The thumbs pass opens the catalog path itself.
  - quote: `which the thumbnail cache attaches by (`thumbs/src/lib.rs:180`).`
  - evidence: There is no ATTACH in crates/thumbcache/src or crates/thumbs/src. crates/thumbs/src/pending.rs:15-16 and :377.
- L319 [wrong-behavior] The thumbnail cache's preparer's lock is no longer bounded. open_writer calls pg_dbfile::Lock::take, which now waits with no time limit (643c21e2). Only its shared hold (Live::shared) is still bounded.
  - quote: `(`crates/thumbcache/src/schema.rs:245`, `:371`); it keeps today's bounded form, since a cache that fails to open is`
  - evidence: crates/thumbcache/src/schema.rs:352-353 (pg_dbfile::Lock::take in open_writer), :395 and :480 (Live::exclusive). crates/dbfile/src/lock.rs:32-44 (Lock::take: 'No time limit applies').
- L330 [missing-symbol] Runner has no folder_removed method, and git history shows none. A removed folder reaches the job through Runner::stop_scans_under and Runner::park_removal.
  - quote: `gone (`Runner::folder_removed`). None of that runs on the writer: these take locks, and on the writer's thread they`
  - evidence: git log -S'fn folder_removed' returns nothing. crates/library/src/runner.rs:226 (stop_scans_under), :232 (park_removal).
- L329 [renamed-or-moved] wake_writer has moved. The cite is now at :315-320 (LibraryService), with a second definition at :602.
  - quote: ``crates/app/src/library.rs:176-180`), queues an added folder's scan (`Runner::scan`), or tells the job a folder is`
  - evidence: crates/app/src/library.rs:315-320 (pub fn wake_writer).
- L336 [renamed-or-moved] Library moved to desktop-library. The Shell's command sites have moved. Both already hand their catalog writes to the window-writes worker thread.
  - quote: `(`shell.rs:312-331`, `:496`) and the `Library` (`desktop/src/library.rs:211-237`). Every ack is posted to the Qt`
  - evidence: crates/desktop-library/src/library.rs:257, :504, :532 (pg_desktop_core::worker::run). crates/desktop/src/shell.rs:183, :571, :799 (worker::run). crates/desktop-gallery/src/gallery/edits.rs:36, :146, :180, :226, :270.
- L341 [renamed-or-moved] controller.rs moved to desktop-shared.
  - quote: `thread-locals of the Qt thread, like the core (`crates/desktop/src/controller.rs:30-33`).`
  - evidence: crates/desktop-shared/src/controller.rs:35-38 (thread_local! static CORE). Moved by 1aa9ab10.
- L352 [missing-path] gallery/state.rs no longer exists. The two-entry details memo is now the details field of the gallery's bridge state. refresh_derived (line 351) has moved too.
  - quote: `revision. They replace the two-entry details memo (`gallery/state.rs:56`, used at `:129-130`).`
  - evidence: git log --diff-filter=D shows crates/desktop/src/gallery/state.rs deleted in 9c0e59b3 (2026-11-23). The memo is crates/desktop-gallery/src/bridges/gallery_state.rs:122-128 (details: `Vec<(FileId, Option<Details>)>`, details_revisions), filled at crates/desktop-gallery/src/gallery/model.rs:410-425 (truncate(2)). refresh_derived is at model.rs:428.
- L354 [wrong-behavior] The saved views are already held whole in memory by pg_app::Views, read once on the point lane when the app opens and updated by each save or delete. The Shell holds only the names it gets from that store.
  - quote: `today (`shell.rs:48`, `:117-129`). The startup worker's slot gives the first value (R9); each view command's ack and`
  - evidence: crates/app/src/views.rs:1-7 and :32-37 (Views.held). crates/app/src/app.rs:200 (point.call(Catalog::views)). crates/desktop/src/shell.rs:63 (saved_views: view_names()) and :209-222.
- L365 [wrong-behavior] The desktop crate now has a harness=false test that builds a QCoreApplication and a QML engine, so its tests do construct QObjects. The shell's unit tests have also moved.
  - quote: `construct no QObject today (`shell.rs:572-619` drives a bare `Controller` and free functions), so that is the only`
  - evidence: crates/desktop/tests/live_reload.rs:1-15 (cxx_qt_lib::QCoreApplication::new(); 'the engine is a QObject'), added in 6c0715ed (2026-12-05). The shell.rs tests are at :1038+.
- L375 [wrong-behavior] The core no longer reads the catalog itself. App::open reads the session's listing, the remembered file and the saved views on the point lane before the window exists (StartReads and Views), and Core::new takes them from app::get().start_reads() and app::get().views(). The controller has also moved to desktop-shared.
  - quote: `and the size synchronously (`crates/desktop/src/shell.rs:39-56`), from `Core::new`, which needs the session's listing,`
  - evidence: crates/app/src/app.rs:42-51 (StartReads), :199-207 (read on the point lane). crates/desktop-shared/src/controller.rs:41-66 (Core::new uses app::get().start_reads(), views().view()). crates/desktop/src/shell.rs:48-63 (ShellRust::default). Added in 3ee33730.
- L377 [renamed-or-moved] These files moved into the area crates.
  - quote: ``Filters`, `FacetChoices` and `FolderModel` reach the same core (`filters.rs:32`, `facet_choices.rs:54`,`
  - evidence: crates/desktop-search/src/filters.rs, crates/desktop-search/src/facet_choices.rs, crates/desktop-library/src/folders.rs (1aa9ab10).
- L381 [wrong-behavior] The window already avoids saying 'no folders' before it is ready: noFolders is gated on win.ready. The cites have moved.
  - quote: `empty it. The roots are in it so the window does not say "no folders" until a point-lane read lands (`Main.qml:562`,`
  - evidence: crates/desktop/qml/Main.qml:711-712 ('Only once the library has started: before that the roots are not read ...'; noFolders: win.ready && library.roots.length === 0). crates/desktop-gallery/qml/GalleryGrid.qml:26 and :177.
- L386 [renamed-or-moved] The app accessor moved to desktop-core.
  - quote: ``APP.get().expect("app::open not called")` (`crates/desktop/src/app.rs:44-51`). So no bridge object that reaches the app`
  - evidence: crates/desktop-core/src/app.rs:13 (static APP), :81-86 (get, APP.get().expect("app::open not called")).
- L389 [renamed-or-moved] settings.rs, notices.rs and folders.rs moved to desktop-shared and desktop-library, and their lines have changed.
  - quote: `property read, `settings.rs:22`, `:26`), `Notices` (`start`, `notices.rs:254`), `FolderModel` (`reload`,`
  - evidence: crates/desktop-shared/src/settings.rs:26 (save_prefs(app::get().prefs(), ..)); crates/desktop-library/src/notices.rs:397-403 (start, app::get().inbox()); crates/desktop-library/src/folders.rs:184 (reload).
- L396 [renamed-or-moved] live_reload.cpp:100 is now show_load_failure (the window for a failed load), not the reload that rebuilds the window.
  - quote: `(`cpp/live_reload.cpp:100`), finds the slot set and reports Ready at once. The controller's core is built once per`
  - evidence: crates/desktop/cpp/live_reload.cpp:100-104 (show_load_failure).
- L401 [renamed-or-moved] screenshot.cpp moved to desktop-shared, and every Main.qml line cite in this paragraph has drifted.
  - quote: `and `shellCore`, which `cpp/screenshot.cpp:82`, `:177` read (`:74`, `:116`); `onClosing`, `onActiveChanged` and`
  - evidence: crates/desktop-shared/cpp/screenshot.cpp:82 (shellCore), :179 (ready). crates/desktop/qml/Main.qml: title :25, current alias :53, ready :90, firstFrame :171-175, shellCore :169, onClosing :210, onActiveChanged :467, onDevicePixelRatioChanged :1017, Component.onCompleted :1019.
- L405 [renamed-or-moved] The stage calls have moved in crates/desktop/src/lib.rs.
  - quote: `(`lib.rs:167`, `:188-190`) are renamed for what they now time.`
  - evidence: crates/desktop/src/lib.rs:236 (pg_stage_init_done), :261-263 (pg_stage_qml_load and pg_stage_qml_loaded).
- L419 [wrong-behavior] A failed open no longer calls process::exit. fatal() logs, shows the box and returns 1, and run returns that status so destructors run. The cited lines and alert.rs have moved (app::open is at lib.rs:221, the failure path at :224-230; alert is now in desktop-core).
  - quote: `- *A failed open.* Today it is fatal before Qt exists: a native error box, then `process::exit(1)``
  - evidence: crates/desktop/src/lib.rs:221-230 (opened = app::open; on Err, return fatal(..)), :361-375 (fatal returns 1; 'run returns it, so the destructors run ... where process::exit would have skipped them'). crates/desktop-core/src/alert.rs. git log -S'process::exit(1)' shows the last change at 284d0505 (2026-11-23).
- L429 [renamed-or-moved] The app module moved to desktop-core. The claim itself still holds.
  - quote: ``app::stop` and `app::shutdown` already tolerate a missing app (`crates/desktop/src/app.rs:55`, `:64`). The window`
  - evidence: crates/desktop-core/src/app.rs:122-123 (stop: if let Some(app) = APP.get()), :131-132 (shutdown).

**Owner decisions:**

- {"line":124,"question":"The point lane, StartReads and the in-memory saved views were built in 3ee33730, outside Parts 1 to 6. Should the plan record them as built, and decide which Part's remaining work they replace? In particular: is Part 3's point lane now 'extend crates/app/src/point.rs' (switching its Role::Pool writable connection to a read connection), and is StartReads in App the 'slot beside the app' that the Startup section describes?","context":"crates/app/src/point.rs (Role::Pool, :118); crates/app/src/app.rs:42-51 and :199-207 (StartReads, read on the point lane while app::open still runs on the main thread before Qt); crates/app/src/views.rs. The Startup section (lines 370-382) still describes a worker that reads the start state, and Components (line 124) describes the point lane as new."}
- {"line":129,"question":"Read connections: the plan opens every non-writer connection with PRAGMA query_only = ON. The code now has a Role per connection and opens read roles with SQLITE_OPEN_READ_ONLY (Role::writes()). Should the plan adopt the Role mechanism (read-only open flags) instead of query_only, or keep query_only for roles that are writable today (Pool, Inbox, Lane)?","context":"crates/catalog/src/role.rs:86-90 (writes() is false for Grid, Watch, ThumbReader, RootsReader); crates/catalog/src/open.rs:106-107 (READ_ONLY flags for read roles); crates/catalog/src/core.rs:236-246 (Reader connections are READ_ONLY). This is BOUNDED_MEMORY_PLAN D3."}
- {"line":91,"question":"One writer versus the FIFO write gate: the catalog now orders in-process writes at a per-file ticket gate (BOUNDED_MEMORY_PLAN 1.4.1, built), with a thread-local Patience that carries a stop flag and a deadline. Does the writer thread replace the gate and Patience, sit on top of them, or should the plan be reshaped around them? How do Patience's `Arc<AtomicBool>` stop and the gate's 5 s give-up relate to the plan's Stop type and its 4 s grace?","context":"crates/catalog/src/transaction.rs:42-90 (Patience, wait_for_writers, keep_waiting), :94-208 (GATES, take_turn, gate_patient, the 1 s yield). Lines 91-93 and 152-229 of the plan do not mention either."}
- {"line":102,"question":"Command thread versus the existing window-writes worker: the GUI's catalog edits (ratings, turns, marks, views, roots, session) already run off the Qt thread, in order, on one thread (crates/desktop-core/src/worker.rs). Does the plan's command thread replace this worker, or grow out of it (adding coalescing, acks and the pending set)?","context":"crates/desktop-core/src/worker.rs:1-6 (since 809183c9, 2026-11-18); its callers are gallery/edits.rs, shell.rs, desktop-library/src/library.rs and desktop-shared/src/settings.rs. The plan never mentions it."}
- {"line":207,"question":"The job's write stop: the plan adds a quit flag to Control that only Runner::stop sets. The job is now a coordinator plus per-drive lanes and crop, removal and upgrade services, each with a Service whose quit only the stop sets (Lanes::stop calls service.quit() on each). Is each Service's quit (through Waker::quitting) the stop the job's writes should carry, instead of a new flag on Control?","context":"crates/library/src/coordinator.rs:765-790 (stop: root.request_stop, then service.quit() for each service and lane); crates/jobs/src/service.rs:172 (quitting) and :227 (quit); crates/jobs/src/control.rs:155-156 and :351-366 (root_stop and per-lane stop)."}

## IMPORT_READS_PLAN.md 1-123

agent a7a3d4c9fcc664245

**Summary:** The plan is badly stale. Step 1's tooling is gone: the gallery CLI with --catalog-dir, --readers, --slots and --buffer-mb, plus pg-perf and PG_PERF_LOG. Step 2's premises have been overtaken: the byte budget and serialized read_the_rest are gone, and per-drive adaptive readers and drive-kind detection exist. About 20 line references have moved or point to deleted files, including crates/edit/src/rewrite, the proptest pin removed in 22940ebc, and video's Unopened, now Error::Unreadable. The core open items have not landed: gather_check error counting, probe_check, the WebP/BMP gathers and the HDD read rule.

- L3 [stale-commit-or-date] The header vouches that the content matches 1b361db7, but much of what it describes has changed since. The CLI is gone (dce78ba0, 2026-11-25). The pg-perf crate and PG_PERF_LOG are gone (094bc085, 2026-11-30). The pass byte budget is gone (14856c5f). Readers are tuned per drive (71d9b1f2, 01f6b2da, 89bd8f23). Most of the line references below have moved.
  - quote: `> Record: content as of commit `1b361db7`, 2026-11-21.`
  - evidence: git log 1b361db7..HEAD has 488 commits; `git show --stat dce78ba0` deletes crates/cli; `git show 094bc085` says 'the pg-perf crate, PG_TRACE, PG_PERF_LOG and --perf are removed'; 14856c5f 'Remove every memory cap'.
- L13 [missing-path] `crates/perf`, `PG_PERF_LOG` and `gallery perf` no longer exist. Only the `import.store` tally survives, now as a pg_span class. Step 1 still relies on all of them as if they were current.
  - quote: `the perf work is committed (f687d0b7: `crates/perf`, `PG_PERF_LOG`, the   `import.store` tally, `gallery perf`)`
  - evidence: git ls-files crates/perf is empty; 094bc085 removed pg-perf and PG_PERF_LOG; dce78ba0 removed the gallery CLI; crates/import/src/lib.rs:228 `const STORE: pg_span::Class = pg_span::Class::nested("import.store")`.
- L15 [wrong-value] The IMPORT_VERSION constant is now at line 25, not 13. Its value is still 1.
  - quote: ``crates/model/src/versions.rs:13` says 1 now.)`
  - evidence: crates/model/src/versions.rs:25 `pub const IMPORT_VERSION: i64 = 1;`
- L20 [wrong-value] The claim still holds: coalesce(a.width, 0) is at grid.rs:26. But line 41 is now FOLDER_JOIN. The `LEFT JOIN analysis a ... a.error IS NULL` join the reference pointed to is now at line 60. IMAGE_SIZE_PLAN.md:196 also lists this line as stale.
  - quote: `(`catalog/src/browse/read/grid.rs:26,41`: width/height 0 until imported)`
  - evidence: crates/catalog/src/browse/read/grid.rs:26 coalesce(a.width, 0); :60 "LEFT JOIN analysis a ON a.file_id = f.id AND a.error IS NULL"; docs/plans/IMAGE_SIZE_PLAN.md:196.
- L21 [wrong-value] The line range has moved. The on-demand thumbnail function `thumbnail` now starts at images.rs:220, with its doc comment at 213-219.
  - quote: `visible thumbnails are made on demand (`app/src/images.rs:207-221`)`
  - evidence: crates/app/src/images.rs:220 `pub fn thumbnail(&self, key: ImageKey, height: ThumbHeight, jpeg: &mut Vec<u8>)`.
- L22 [renamed-or-moved] runner.rs:497-498 is now test code, and the pass list no longer lives in runner.rs. The Thumbs pass is crates/library/src/passes.rs:524, and it reads whole through Read::File (crates/thumbs/src/lib.rs:744). Its MFT-order list is no longer an ORDER BY in thumbcache/src/reader.rs:83. It is a keyset walk of `files_present_order` in crates/thumbs/src/pending.rs.
  - quote: `the Thumbs pass reads every file whole after it (`runner.rs:497-498`, MFT order, `thumbcache/src/reader.rs:83`)`
  - evidence: crates/library/src/runner.rs:497 is inside `#[test] fn a_walk_refused_by_a_lease_is_tried_again_after_it`; passes.rs:524 `impl Pass<Cx<'_>> for Thumbs`; thumbs/src/lib.rs:744 `Read::File`; thumbs/src/pending.rs:6,50,96 (files_present_order, file_ref low 48 bits); thumbcache/src/reader.rs:75-90 is ReaderPool.
- L24 [wrong-value] The import flush instruction-count passage (about 290,000 instructions a store) has moved to PROFILING.md:1029-1032. Line 1010 is now a migration-14 history note.
  - quote: `instruction counts, `PROFILING.md:1010`)`
  - evidence: docs/reference/PROFILING.md:1030-1032 '(`ir::catalog::import_flush::batch`, 500 stores ...) ... about 290,000 for the store itself'.
- L39 [missing-path] perf/src/lib.rs no longer exists. The pass verdict is now `busiest_stage` in pg-jobs, which picks the stage with the largest share and has no 60% thresholds.
  - quote: `The perf log's printed verdict (60% thresholds, `perf/src/lib.rs:613-620`) is not the decision rule; the fields are.`
  - evidence: crates/perf removed in 094bc085; crates/jobs/src/pipeline.rs:634 `let verdict = busiest_stage(...)`, :704-711 (largest share wins, no threshold).
- L34 [status-stale] This is written as something still to do, but it has landed. tools/purge.ps1 was committed in 89bd8f23 and exits 1 on any NTSTATUS other than success.
  - quote: `cold = `purge.ps1` (made to fail on a non-zero NTSTATUS; committed under `tools/` so it can be reproduced)`
  - evidence: git show --stat 89bd8f23 adds tools/purge.ps1; tools/purge.ps1:4-5,101-103.
- L38 [missing-symbol] `--catalog-dir` belonged to the removed gallery CLI. The headless driver takes `--home <dir>`, plus `--create` for a new one.
  - quote: `Scratch catalogs only (`--catalog-dir D:\PhotoGallery\scratch\import_reads\...`)`
  - evidence: dce78ba0 deletes crates/cli; crates/driver/src/main.rs:65-71 `Run { home: PathBuf, create: bool, ... }`.
- L41 [missing-symbol] The `gallery import` subcommand, `--no-dups` and PG_PERF_LOG are all gone. The import now runs as a pass of `pg-driver run --passes`, and the pipeline.report fields (writer_busy_pct, workers_wait_reads_pct) go to the run log. Those fields still exist.
  - quote: `M1. NVMe, the whole library, HEAD, defaults: `gallery import --no-dups` with `PG_PERF_LOG`.`
  - evidence: dce78ba0 (CLI removed; 'The gallery binary is the app only'); 094bc085 (PG_PERF_LOG removed); crates/driver/src/main.rs:78-80 `--passes`; crates/jobs/src/pipeline.rs:648,653 workers_wait_reads_pct / writer_busy_pct.
- L43 [missing-symbol] `gallery thumbs` was removed with the CLI. The Thumbs pass is now run with `pg-driver run --passes thumbs --height <PX>`. Without a height the pass does nothing.
  - quote: `Then `gallery thumbs` on the same catalog`
  - evidence: crates/driver/src/main.rs:75-80 (`--height`, `--passes`); crates/library/src/passes.rs:526-530 (no height: pass skipped).
- L56 [status-stale] This query is described as still to be built, but it exists. `pg_platform::drive` reads the seek penalty, or queue/rotational on Linux, per physical disk behind a volume. It gives Kind::{Rotational, Solid, Unknown}. Today Unknown is not treated as 'no seek penalty': the reader tuner starts an unknown drive at one reader, the conservative case.
  - quote: `The drive kind comes from `IOCTL_STORAGE_QUERY_PROPERTY` /   `StorageDeviceSeekPenaltyProperty` per volume in `pg-platform` (Linux: `/sys/dev/block/M:m/queue/rotational`; other   platforms: unknown), with "unknown" or a failed query treated as no seek penalty (today's behaviour).`
  - evidence: crates/platform/src/drive.rs:1-12, :272 parse_seek_penalty, :502 StorageDeviceSeekPenaltyProperty, :592 queue/rotational; crates/jobs/src/tuner.rs:281-283 (Rotational 2, Solid 4, Unknown 1); commit 01f6b2da 'Adaptive readers: start an unknown drive at one reader'.
- L60 [missing-symbol] `--slots`, `--buffer-mb`, `--readers`, `PipelineArgs` and the CLI's args.rs are gone. The only pin left is `pg-driver run --pin-readers N`, and slots follow from the reader count. The app's import options are no longer at runner.rs:661. They come from `cx.inner.options(TunedPass::Import)` in passes.rs:383, which gives `Readers::Auto` (tuned up to MAX_READERS = 16) unless pinned. An SSD reader sweep has also been run and recorded (IO.md 'Reader sweep on the SSDs', 2026-11-28).
  - quote: `A sweep 8/16/32/64   with `--slots` and `--buffer-mb` pinned to what the change would adopt (today `--readers` also scales both,   `args.rs:53-55`). Adopted as `Options::header_reads` for the app's import (`runner.rs:661`) and `gallery import`   (`readers` becomes `Option` in `PipelineArgs`).`
  - evidence: git ls-tree 1b361db7 has crates/cli/src/args.rs, HEAD does not; crates/driver/src/main.rs:81-83 `pin_readers`; crates/jobs/src/pipeline.rs:117-124 Readers::{Fixed,Auto}; crates/library/src/inner.rs:117-141; crates/library/src/passes.rs:383; crates/jobs/src/tuner.rs:35 MAX_READERS 16; docs/reference/IO.md:8-22.
- L63 [wrong-behavior] The pass byte budget, gather admissions and the one-oversize-read rule were all removed. A pass is now bounded only by its slot count, with no byte cap, by decision. The cited pipeline.rs lines no longer hold that logic.
  - quote: `The memory bound is stated correctly in the doc: budget + readers x   `GATHER_CAP` + one whole file (gather admissions are checked, `pipeline.rs:583,737`; growth is counted, not checked,   `:674-685,787`).`
  - evidence: 14856c5f 'Remove every memory cap ... Gone: the per-pass byte budget (buffer_bytes, Options::budget ...) ... the one-oversize-read-at-a-time rule'; crates/jobs/src/pipeline.rs:8-12 ('never their bytes ... no memory cap, by decision'); Pool at :2790-2942 has only `slots`.
- L65 [wrong-value] Both line references have moved. The pool's notify_all calls are now pipeline.rs:2907, 2926, 2935 and 2940. control.rs:271 is now the `Checkpoint` enum, and the per-item checkpoint lock is in `checkpoint_until` at control.rs:512-513. Readers are also capped at MAX_READERS = 16 under auto tuning, so '32+ readers' only applies to a pinned run.
  - quote: `With 32+ readers, measure the pool's `notify_all` wakeups (`:759,772,783`) and the per-item   checkpoint mutex (`control.rs:271`)`
  - evidence: crates/jobs/src/pipeline.rs:2907,2926,2935,2940; crates/jobs/src/control.rs:268-279 (enum Checkpoint), :512-513 (`self.paused.lock()` in checkpoint_until); crates/jobs/src/tuner.rs:35.
- L66 [status-stale] Per-drive depth already exists. Each lane, which is one physical drive, has its own reader tuner with a prior by drive kind, and learned profiles per drive.
  - quote: `No   per-drive depth unless the sweep shows NVMe and HDD optima conflict.`
  - evidence: crates/library/src/tuning.rs (LaneTuner bound per drive), crates/jobs/src/tuner.rs:281-283, crates/model/src/profile.rs; commit 71d9b1f2 'Part C: adaptive reader tuning per drive'.
- L69 [wrong-behavior] This is only partly true now. IO.md:49 still has the ~1,600 files/s decoding line, and STORAGE.md:34 repeats it. But STORAGE.md:24-26 now says 8 is only the default reader count and that library lanes tune each pass up to 16 unless pinned.
  - quote: `update `IO.md`/`STORAGE.md` (they still say   decoding bounds the import above ~1,600 files/s and "8 readers ... plain std::fs::File reads").`
  - evidence: docs/reference/STORAGE.md:24-26 ('`pg_jobs::pipeline::READERS` (8) as the default reader count; library lanes tune each pass up to `pg_jobs::tuner::MAX_READERS` (16) unless pinned. The reads are plain `std::fs::File` reads.'); docs/reference/IO.md:49.
- L80 [wrong-value] `Input::open` is now at ffi.rs:113.
  - quote: `a probe-only open in `Input::open` (`video/src/ffi.rs:93`)`
  - evidence: crates/video/src/ffi.rs:113 `pub(crate) fn open(path: &Path) -> Result<Self>`.
- L83 [renamed-or-moved] pg-video no longer has an `Unopened` error. 389d81f8 (typed errors) replaced it with `Error::Unreadable { path, source }`, built by `unreadable()` in ffi.rs.
  - quote: `so `Unopened` and   error texts don't change`
  - evidence: git show 2c9718b4:crates/video/src/ffi.rs:95 used `crate::unopened::Unopened`; now crates/video/src/error.rs:14 `Unreadable {`, crates/video/src/ffi.rs:45,115-116; `git log -S"crate::unopened::Unopened"` -> 389d81f8.
- L84 [wrong-behavior] The probe no longer opens a decoder. Size and sample aspect ratio come from the stream's codec parameters, which `avformat_find_stream_info` fills. `Decoder::open` is now used only by the frame path. Read literally ('Decoder::open ... SAR comes from the decode'), the text describes a probe that no longer exists.
  - quote: `No change to   `find_stream_info` or `Decoder::open` (H.264 SAR comes from the decode).`
  - evidence: crates/video/src/lib.rs:137-148 ('Its size and aspect ratio are the stream's parameters (what a decoder opened on it would report), so no decoder is opened for them'; `stream.sample_aspect_ratio()`); introduced in 809183c9; crates/video/src/ffi.rs:172 avformat_find_stream_info.
- L86 [wrong-value] The ffmpeg clip encoding has moved to `encode_clips` at video.rs:85-121.
  - quote: `(ffmpeg CLI as `crates/library/tests/video.rs:79-114``
  - evidence: crates/library/tests/video.rs:85 `fn encode_clips(exe: &Path) -> Result<PathBuf>` through :121.
- L91 [missing-symbol] `read_the_rest` and its serialization (`pool.oversize`) no longer exist. A gather that gives nothing falls back to the unserialized `Reader::read_rest`. The reason given for a third 'Whole' outcome no longer applies as written.
  - quote: `so a many-frame WebP     doesn't go through the serialized `read_the_rest``
  - evidence: `git log -S"fn read_the_rest"` -> removed in 71d9b1f2; 14856c5f removed 'the one-oversize-read-at-a-time rule'; crates/jobs/src/pipeline.rs:2636 `fn read_rest`, :2740-2750 (fallback, no lock).
- L92 [wrong-value] The WebP code in pg-container has moved: `webp_chunks` is at 723-752 and `WebpAnimation` at 838-866.
  - quote: ``container/src/lib.rs:675-790``
  - evidence: crates/container/src/lib.rs:723-724 `pub fn webp_chunks`, :838-866 WebpAnimation.
- L98 [wrong-value] The claim holds: container has no workspace dependencies. But line 8 of crate-layers.txt is now `env:`, and `container:` is on line 22.
  - quote: ``pg-container` has no internal     dependencies, `tools/crate-layers.txt:8``
  - evidence: tools/crate-layers.txt:8 'env:', :22 'container:'; crates/container/Cargo.toml [dependencies] crc32fast, tracing only.
- L100 [renamed-or-moved] The rewrite tree was moved from pg-edit into pg-codec.
  - quote: `including files written by the app's own WebP rewrite (`crates/edit/src/rewrite/webp.rs`)`
  - evidence: 8e96dbd4 '(D: the codec's rewrite tree moves to crates/codec/src/rewrite'; git ls-files shows crates/codec/src/rewrite/webp.rs and no crates/edit/src/rewrite.
- L102 [wrong-behavior] The container's proptest no longer pins a case count. The `ProptestConfig::with_cases(200)` line was removed in 22940ebc, before the record commit. The proptest block is now at lib.rs:1380 and runs proptest's default count.
  - quote: `proptest case count pinned as `container/src/lib.rs:1295`.`
  - evidence: `git log -S"with_cases(200)" -- crates/container/src/lib.rs` -> 22940ebc removed it; crates/container/src/lib.rs:1380 `proptest::proptest! {` with no config.
- L107 [wrong-value] The behavior is still open: gather_check still stops on a gather error with `?`. But the `?` calls are now at lines 86 and 88. Lines 69-71 are argument parsing and file collection.
  - quote: ``?` (`gather_check.rs:69-71`)`
  - evidence: crates/import/examples/gather_check.rs:86 `pg_container::png_import_bytes(&mut file)?`, :88 `pg_container::jpeg_import_bytes(&mut file)?`.
- L109 [wrong-value] `Positioned::read`'s read_exact is now at line 454.
  - quote: `(`Positioned::read`'s   `read_exact`, `container/src/lib.rs:404`)`
  - evidence: crates/container/src/lib.rs:451-455.
- L113 [wrong-value] Most of these doc targets have moved. STORAGE.md's order/read text is now lines 23-26 and its NVMe row line 34. crates/README.md's Import paragraph is now 373-379, and 336-341 is catalog text. args.rs:32-33 referred to the CLI's PipelineArgs, which is deleted. import/src/lib.rs:140 was the read-by-name comment, now at 341-358 inside the read closure. pipeline.rs:4-6 and import/src/lib.rs:7-9 are still correct.
  - quote: ``STORAGE.md:17,33`, `crates/README.md:336-341`, `pipeline.rs:4-6`, `args.rs:32-33`, `import/src/lib.rs:7-9,140`,`
  - evidence: docs/reference/STORAGE.md:23-26,34; crates/README.md:373-379; `git show 2c9718b4:crates/cli/src/args.rs:32-33` = PipelineArgs (crates/cli deleted in dce78ba0); crates/import/src/lib.rs:341-358.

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
- L10 [wrong-value] The coalesce line and the join have moved.
  - quote: `(`crates/catalog/src/browse/read/grid.rs:25`). A failed   analysis (the `a.error IS NULL` join, line 41)`
  - evidence: crates/catalog/src/browse/read/grid.rs:26 holds `coalesce(a.width, 0), coalesce(a.height, 0)`; :60 holds `LEFT JOIN analysis a ON a.file_id = f.id AND a.error IS NULL`
- L12 [wrong-value] The Entry fields and methods have moved because Entry gained link/content_gen/turns_queued/volume/verdict/fix.
  - quote: ``Entry.width/height: u32`, 0 = unknown (`crates/model/src/grid.rs:25-27`); `Entry::aspect()` returns 1.0   (`:98`), `shown_size()` returns (0, 0) (`:93`); only the private `stored_size()` already returns `Option` (`:138`).`
  - evidence: crates/model/src/grid.rs:41-44 width/height; :174 shown_size; :179 aspect; :219 stored_size
- L14 [renamed-or-moved] items.rs moved to the pg-desktop-gallery crate, and the lines have drifted.
  - quote: ``Grid::placement`   (`crates/client/src/grid.rs:267`) and `GalleryModel::aspect` (`crates/desktop/src/gallery/items.rs:63`) default a   missing entry to 1.0; `image_aspect` (`items.rs:47`)`
  - evidence: crates/client/src/grid.rs:288 placement (map_or(1.0 at :293); crates/desktop-gallery/src/gallery/items.rs:71 aspect, :48 image_aspect; crates/desktop/src/gallery/items.rs no longer exists (1aa9ab10)
- L18 [wrong-value] The QML moved to crates/desktop-gallery/qml, and the lines in all three QML/Rust sites have drifted.
  - quote: ``shownImageAspects[index] ?? 1`, `shownAspects[index] ?? 1` (`GridRow.qml:197-198`); `Viewer.qml:78`,   `MediaView.qml:36` and Rust `viewport.rs:90` test `fw > 0 && fh > 0`; `pg_wording::info(path, (u32,u32), ..)`   tests `w > 0` for "not imported" (`crates/wording/src/lib.rs:233-251`).`
  - evidence: crates/desktop-gallery/qml/GridRow.qml:234-235; Viewer.qml:86 `zoomable: fw > 0 && fh > 0 && still`; MediaView.qml:41 `playScale: fw > 0 && fh > 0 ?`; crates/client/src/viewport.rs:90 unchanged; crates/wording/src/lib.rs:281-301 `info`, `if w > 0` at :289
- L21 [renamed-or-moved] The desktop Yandex glue moved to pg-desktop-search, and Hit.size has moved.
  - quote: ``Hit.size` is `Option<(u32, u32)>` (`crates/app/src/yandex.rs:193`) but `hit_aspect` flattens it to   1.0 and `hit_size` to (0, 0) (`crates/desktop/src/yandex.rs:84-94`).`
  - evidence: crates/app/src/yandex.rs:222 `pub size: Option<(u32, u32)>`; crates/desktop-search/src/yandex.rs:87-97 hit_aspect/hit_size
- L23 [wrong-value] The line has moved.
  - quote: ``turned.reshaped |= fresh.aspect() != entry.aspect()` (`crates/client/src/grid.rs:514`).`
  - evidence: crates/client/src/grid.rs:636 `turned.reshaped |= fresh.aspect() != entry.aspect();`
- L51 [wrong-value] The functions have moved.
  - quote: ``jpeg_scale_denom*` (`model/src/analysis.rs:151,158``
  - evidence: crates/model/src/analysis.rs:176 `jpeg_scale_denom_min`, :183 `jpeg_scale_denom`
- L64 [wrong-value] The video guards have moved. The gif.rs reference points one line past the `w > 0` guard.
  - quote: `Existing zero guards that become `Size` constructors: `video/src/lib.rs:127-130,310-312`, `codec/rewrite/op.rs:25`, `codec/rewrite/bmp.rs:23`, `codec/rewrite/gif.rs:17,93``
  - evidence: crates/video/src/lib.rs:145-147 `if w == 0 || h == 0`, :329-331 `if dw == 0 || h == 0`; crates/codec/src/rewrite/gif.rs:92 `if descriptor.interlaced() && w > 0` (:93 is a comment)
- L68 [other] `entry_columns!` also reads `coalesce(a.exif_orientation, a.orientation, 1)`, which turns an unknown orientation into upright in the same way. This list and the one at line 209 leave it out.
  - quote: ``coalesce(a.frames, 1)` and `coalesce(a.orientation, 1)` in the same `entry_columns!``
  - evidence: crates/catalog/src/browse/read/grid.rs:29 `coalesce(a.exif_orientation, a.orientation, 1)` (also present at 62546504)
- L78 [renamed-or-moved] Both files now live in pg-desktop-search. Section E's Yandex edits touch the new paths.
  - quote: `During planning, `crates/desktop/src/yandex.rs` and   `bridges/yandex_state.rs` had uncommitted changes`
  - evidence: git ls-files: crates/desktop-search/src/yandex.rs, crates/desktop-search/src/bridges/yandex_state.rs; 9e3078ca touched the old crates/desktop paths before the split 1aa9ab10
- L96 [wrong-value] The swap copies have moved. pg-video also has a second file-size swap in its frame path that the list leaves out.
  - quote: ``crates/codec/src/decode.rs:40` (`Info::upright`),   `crates/analysis/src/analyze.rs:157` and `:229`, `crates/video/src/lib.rs:133`, `crates/catalog/src/lookup.rs:217`   (`crop_source`, whose `CropSource.width/height` become a `Size`), `Entry::shown_size`/`stored_size`   (`model/src/grid.rs:94,140`).`
  - evidence: decode.rs:40 unchanged; analyze.rs:264 and :349; video/src/lib.rs:150 and :338 (`let (uw, uh) = if orientation.swaps_axes() { (h, dw) } else { (dw, h) }`); catalog/src/lookup.rs:241; model/src/grid.rs:175 and :221
- L106 [wrong-value] Entry is now 80 bytes, and the assertion and its comment have moved.
  - quote: `` `Option<Size>` is 8 bytes, so the `size_of::<Entry>() == 64`   assertion (`grid.rs:54`) holds (update its comment). ``
  - evidence: crates/model/src/grid.rs:72-76 `// The fields come to 79 bytes, padded to 80 ...` and `assert!(size_of::<Entry>() == 80, ...)`
- L111 [wrong-value] Both have moved.
  - quote: ``entry_columns!`/`entry_from_row` (`crates/catalog/src/browse/read/grid.rs:25,61`)`
  - evidence: crates/catalog/src/browse/read/grid.rs:24-31 entry_columns! (coalesce at :26), :96 entry_from_row (width/height at :107-108)
- L113 [wrong-behavior] inbox.rs builds `pg_model::inbox::InboxEntry` (imported as `Entry`), not the grid Entry, and reads no width or height. It was not a size reader even at 62546504. The other references have drifted.
  - quote: `Other readers: `crates/catalog/src/inbox.rs:239,252` (build `Entry`),   `lookup.rs:207` (`crop_source`), `borders.rs:45`, `queue.rs:362` (turn swap, SQL-side), `sql.rs:50``
  - evidence: crates/catalog/src/inbox.rs:51 `use pg_model::inbox::{... InboxEntry as Entry ...}`, :240/:253 build it, with no width/height in the file; lookup.rs:222 crop_source; borders.rs:47-48 `SELECT width, height FROM analysis`; queue.rs:393 `UPDATE analysis SET width = height, height = width`; sql.rs:46-51 has_borders!
- L119 [wrong-value] Both have moved.
  - quote: ``Analysis.width/height` (`crates/model/src/analysis.rs:31-33`) -> `size: Size`; the writer   (`crates/catalog/src/writers.rs:527-528`)`
  - evidence: crates/model/src/analysis.rs:56-58; crates/catalog/src/writers.rs:1118-1119 (`a.width, a.height` in the analysis insert)
- L122 [wrong-value] The refusals have moved.
  - quote: ``pg-video` probe (refuses zero today, `lib.rs ~128, ~310`)`
  - evidence: crates/video/src/lib.rs:145 and :329
- L124 [wrong-value] The pg-container lines have moved.
  - quote: ``GifImage`   `width/height: u16` (`lib.rs:871-873`, read at `:1004-1005`, zero possible)`
  - evidence: crates/container/src/lib.rs:904 struct GifImage, :910/:912 width/height u16, :1046-1047 `u16_at(i + 5)`/`u16_at(i + 7)`, :792-793 vp8x_with_canvas
- L131 [wrong-value] The lines have moved. `store_borders` is now `BordersWriter::store_borders`, and its `size` parameter is `Option<(u32, u32)>` (`None` keeps the stored size), so it becomes `Option<Size>`, not `Size`.
  - quote: `` `Poll::sized` (`crates/app/src/yandex.rs:193`, `yandex/images.rs:120`) -> `Option<Size>` (a decoded size of zero   is `None`). `store_borders(size)` (`writers.rs:843`) takes `Size`. ``
  - evidence: crates/app/src/yandex.rs:222 Hit.size, :281 Poll.sized; crates/app/src/yandex/images.rs:100 Picture.size, :121 Fetched.size, :299 Measured.size; crates/catalog/src/writers.rs:1437-1442 `pub fn store_borders(&mut self, item: &WorkItem, size: Option<(u32, u32)>, ...)`
- L134 [wrong-value] A struct literal appears in only 3 files. bench/ir/linux.rs only returns the type (`-> Analysis {`), and model/src/analysis.rs only defines it. This was the same at 62546504.
  - quote: ``Analysis` is constructed in 5 files (`crates/analysis/src/analyze.rs`, `crates/bench/benches/ir/linux.rs`, `crates/catalog/src/test_support.rs`, `crates/catalog/src/writers.rs`, `crates/model/src/analysis.rs`)`
  - evidence: git grep -n "Analysis {" HEAD -- crates: literals at analysis/src/analyze.rs:196,350; catalog/src/test_support.rs:203; catalog/src/writers.rs:2507,2631,2731,2819; bench/benches/ir/linux.rs:52 is `fn analyze_jpeg(...) -> Analysis {`
- L136 [wrong-value] All of these lines have moved.
  - quote: ``analyze.rs:121-122` takes `dims.width/height` from `Decoder::dimensions` (`codec/src/decode.rs:186-199`, returning `Dims`); `FileBorders { width, height }` (`analyze.rs:189-193`), `Probe.width/height` (`video/src/lib.rs:54-56`, `display_width` at `:104` already floors at 1)`
  - evidence: analyze.rs:200-201 `width: dims.width, height: dims.height`; decode.rs:191-210 `dimensions`; analyze.rs:301 `pub struct FileBorders`; video/src/lib.rs:58-62 Probe width/height; :110-112 display_width with `.max(1)`
- L141 [wrong-value] The MIN_SIDE comparisons have moved.
  - quote: ``MIN_SIDE` comparisons (`analyze.rs:162`, `catalog/src/sql.rs:50`, `driver/src/borders.rs:37`)`
  - evidence: analyze.rs:269 `>= detection::MIN_SIDE`; catalog/src/sql.rs:51 `min(width, height) >= `; driver/src/borders.rs:55 `if w.min(h) >= detection::MIN_SIDE`
- L155 [wrong-value] Both methods have moved.
  - quote: ``Grid::placement` (`grid.rs:267`) and `Grid::plan` (`grid.rs:288`) pass `Entry::aspect()` straight through.`
  - evidence: crates/client/src/grid.rs:288 placement, :309 plan (justify_into over Entry::aspect at :314)
- L156 [wrong-value] The line has moved.
  - quote: ``turned.reshaped` (`grid.rs:514`)`
  - evidence: crates/client/src/grid.rs:636
- L163 [renamed-or-moved] The desktop gallery code is now in the pg-desktop-gallery crate. The bridge and model references in this bullet have moved too.
  - quote: ``crates/desktop/src/gallery/items.rs`: the aspect roles change meaning.`
  - evidence: crates/desktop-gallery/src/gallery/items.rs; roles in crates/desktop-gallery/src/gallery/roles.rs:20,22; gallery_state.rs:67-70 and :168-169 (viewed_full_width/height); gallery_bridge.rs:92-94; gallery/model.rs:474-477 (set_viewed_full_width/height); items.rs:286 passes `e.shown_size()` to pg_wording::info
- L170 [wrong-value] The QML now lives in crates/desktop-gallery/qml, and every line in this bullet has drifted. tst_media_view has a second fw: 0, fh: 0 case outside the cited range, which was already there at 62546504 (lines 129-130). A fourth GridCell test, tst_gridcell_volume.qml, also passes itemAspect/itemImageAspect. The stub moved to a view/ subfolder.
  - quote: `QML: the two `?? 1` in `GridRow.qml:197-198` go. `GridCell.qml:71` takes `itemWidth``
  - evidence: GridRow.qml:234-235; GridCell.qml:90 `width: cell.itemAspect * cell.rowHeight`; borders overlay GridCell.qml:275-290 (visible at :279); comment 'Files not imported yet have no size' at GridCell.qml:109; Viewer.qml:49-50 fw/fh, :86 zoomable, :304 and :321 setMedia, :551-552 fw/fh to MediaView; MediaView.qml:41 playScale, :95-101; tst_gridrow.qml:74-75, :425-428; crates/desktop/tests/qml/stubs/pg/gallery/view/GalleryModel.qml:21-22; tst_media_view.qml:81-82 and :157-158; crates/desktop/tests/qml/tst_gridcell_volume.qml references itemAspect
- L178 [wrong-value] The function and its test have moved.
  - quote: `` `pg_wording::info` takes `Option<Size>` (`crates/wording/src/lib.rs:233-251`; test at `:1019-1022`). ``
  - evidence: crates/wording/src/lib.rs:281-301 `pub fn info`; test `info("D:/a.jpg", (0, 0), ...)` at :1203-1204
- L179 [wrong-value] `viewport.rs:61-62` are the window `width`/`height` defaults, not the media size; the `fw`/`fh` fields are at :37-38, with defaults at :58-59. This file has not changed since 62546504, so the reference was off from the start. The desktop viewport moved to pg-desktop-gallery.
  - quote: ``pg_client::viewport` (`viewport.rs:61-62,90,135`): `set_media` takes `Option<Size>`; `zoomable`/`fit_zoom` match on   it; `crates/desktop/src/viewport.rs:55` builds `Option<Size>``
  - evidence: crates/client/src/viewport.rs:37-38 `fw: f64, fh: f64`, :58-59 defaults, :61-62 `width: 0.0, height: 0.0`, :89-96 zoomable/fit_zoom, :135 set_media; crates/desktop-gallery/src/viewport.rs:56 `set_media`
- L181 [wrong-value] The wire loop has moved and grown (spans and idle accounting). The `[0, 0, w, h]` pass-through is still there.
  - quote: ``crates/driver/src/borders.rs:29-45` (the border wire)`
  - evidence: crates/driver/src/borders.rs:27-62 `serve`; size read at :44-46, `[0, 0, w, h]` at :58-59
- L185 [wrong-value] The Yandex QML moved to pg-desktop-search, and the lines have drifted.
  - quote: ``ResultTile.qml:177` and `YandexPanel.qml:310` test it instead of `> 0``
  - evidence: crates/desktop-search/qml/ResultTile.qml:174 `tile.imageWidth > 0 ?`; crates/desktop-search/qml/YandexPanel.qml:315 `yandex.previewWidth > 0 ?`
- L189 [wrong-value] Every comment except the layout.rs one has moved, and the desktop files are now in the area crates.
  - quote: `Reword the "0 until imported / 1 before the import" comments: `model/grid.rs:24,92,97`, `items.rs:46,119`,   `desktop/yandex.rs:8,84`, `GridCell.qml:90`, `Viewer.qml:43`, `MediaView.qml:81`, `client/grid.rs:261`,   `client/layout.rs:248-249`.`
  - evidence: model/src/grid.rs:41, :173, :178; desktop-gallery/src/gallery/items.rs:47, :133; desktop-search/src/yandex.rs:7, :86, :94; desktop-gallery/qml/GridCell.qml:109; Viewer.qml:48; MediaView.qml:95; client/src/grid.rs:287; client/src/layout.rs:248-249 unchanged
- L195 [wrong-value] This is ambiguous and partly stale. The web-client docs cite `grid.rs:74-76`, `grid.rs:79-82` and `layout.rs:16-18`. The listed values look like the intended targets, but `Entry::shown_size`/`aspect` are now at model/src/grid.rs:173-182. layout.rs:25-27 is still correct for clamp_aspect.
  - quote: `fix the   stale line references (`grid.rs:98-101`, `layout.rs:25-27`)`
  - evidence: docs/webclient/WEB_CLIENT_DESIGN.md:516 and :1312 cite 'model grid.rs:74-76', 'grid.rs:79-82', 'layout.rs:16-18'; crates/model/src/grid.rs:173-182; crates/client/src/layout.rs:25-27
- L233 [wrong-value] Both lines have moved.
  - quote: `The SQL `width = height, height = width` swap (`queue.rs:362`) and `coalesce(?6, width)` in `store_borders`   (`writers.rs:822`)`
  - evidence: crates/catalog/src/queue.rs:393; crates/catalog/src/writers.rs:1418
- L256 [renamed-or-moved] The Rust code that section E edits is no longer in pg-desktop. It is in pg-desktop-gallery (items, bridges, viewport, QML) and pg-desktop-search (Yandex).
  - quote: `6. `pg-desktop` (Rust), then QML + QML tests, then docs.`
  - evidence: 1aa9ab10; crates/desktop-gallery/Cargo.toml name = "pg-desktop-gallery"; crates/desktop-search/Cargo.toml name = "pg-desktop-search"
- L260 [wrong-value] The test pins have moved, and the Yandex test is now in pg-desktop-search.
  - quote: ``crates/catalog/src/browse/read/tests.rs:891` (`((0, 0), 1.0)` -> `(None, None)`), `yandex.rs:689-692`,   `crates/wording/src/lib.rs:1019-1022`, the layout tests/properties and `laws.rs`, `crates/client/src/grid.rs:562-580` and   `tests/grid_laws.rs:12-30` builders, `catalog/browse/read/tests.rs:77-82`, `catalog/fixture/raw.rs:220-237``
  - evidence: catalog/src/browse/read/tests.rs:1082 `((0, 0), 1.0)`; crates/desktop-search/src/yandex.rs:712-714; wording/src/lib.rs:1203-1204; client/src/grid.rs:729-752 `fn entry`; client/tests/grid_laws.rs:12-35; catalog/src/browse/read/tests.rs:87 `let mut e = Entry {`; catalog/src/fixture/raw.rs:252-275 AnalysisRow
- L276 [renamed-or-moved] The Rust tests for the touched desktop code are now in the area crates. The QML tests are still under crates/desktop/tests/qml.
  - quote: `then `pg-desktop` Rust tests and the QML tests`
  - evidence: 1aa9ab10; crates/desktop-gallery, crates/desktop-search; crates/desktop/tests/qml/*.qml
- L278 [wrong-value] The wasm32 note in crates/README.md has moved.
  - quote: `(`just lint`, `crates/README.md:290`)`
  - evidence: crates/README.md:296 '`just lint` also checks that `pg-model` and `pg-client` build for WebAssembly'; tools/lint.py:45

**Owner decisions:**

- {"line":3,"question":"Should the plan be re-anchored now, or kept as a design record and re-anchored only when implementation starts? It also has no Status table: should one be added saying 'not started'?","context":"Nothing in the plan has landed: there is no crates/model/src/dimensions.rs, Entry still has width/height u32, and there is no ROLE_SIZED or viewedSized. Since 62546504 the tree has moved by 262 commits. The plan's own rule is that line numbers are 'compiler-led' beyond the inventory, so whether to refresh every reference is the owner's call."}
- {"line":161,"question":"Section E and the Order of work assume one pg-desktop crate. After the split into pg-desktop-core/-gallery/-search/-shared, which crate should own the new `sized` roles and properties (gallery for itemSized/viewedSized, search for the Yandex counterpart)? Should qt_int's home (now pg_desktop_core::rows) be named in the plan?","context":"1aa9ab10 split the desktop app. The Yandex bridge, gallery bridge, viewport and QML now sit in separate crates with their own cxx-qt builds, so the plan's single 'pg-desktop' step now spans several crates."}

## LINT_TOOLS.md 1-62

agent ace009c6245e2bbe1

**Summary:** The doc is substantially stale. The 'Already in just lint' table is out of date: it omits about ten lint.py steps, still lists cargo deny (moved out 2026-11-19), and says missing_docs is off when it is on. It also gives the wrong ruff pin location and pins the toolchain to nightly-2026-11-06 instead of 11-26. The cargo-hack rationale is outdated, and the record header predates later edits. The installed-tool and decision sections are mostly still accurate.

- L7 [wrong-value] The pinned toolchain is no longer nightly-2026-11-06. The doc's own miri and llvm-cov rows already name nightly-2026-11-26, so the doc also contradicts itself.
  - quote: `The project pins `nightly-2026-11-06` in `rust-toolchain.toml`, which is the active toolchain`
  - evidence: rust-toolchain.toml:4 `channel = "nightly-2026-11-26"`. Changed in a5f48b78 (2026-11-27, 'Bump the pins to their latest releases'). The components now also include llvm-tools-preview (5b97f85e).
- L3 [stale-commit-or-date] The record header vouches for content as of 8561ca80, but 5b97f85e (2026-12-02) and 863b3550 (2026-12-03) edited the miri and llvm-cov rows afterwards without updating it. Several claims were also already wrong at 8561ca80: cargo deny had left `just lint` on 2026-11-19 (b129e8b9), missing_docs had been on since 2026-11-22 (f20e5643), and ruff was pinned in pyproject.toml.
  - quote: `> Record: content as of commit `8561ca80`, 2026-11-27.`
  - evidence: git log -- docs/plans/LINT_TOOLS.md: e8b2db6e added the header; 5b97f85e and 863b3550 changed table rows later and left the header alone. git show 8561ca80:pyproject.toml has `ruff==0.17.5`.
- L12 [wrong-behavior] The table that follows is not the list of tools/lint.py's steps. It leaves out several steps (the extra feature clippy runs, the fuzz fmt and clippy, png-decoders metadata, uv lock --check, npm ci --dry-run, check_feature_coverage.py, check_ffmpeg_pin.py, check_doc_refs.py) and lists one step lint.py does not run (cargo deny). The recipe also runs `_qt` (tools/check_qt.py) before it.
  - quote: ``just lint` runs `tools/lint.py`, after the tool-version checks, and then `lint-qml`. These are its steps.`
  - evidence: Justfile:172 `lint: _qt _lint-tools && lint-qml`. The tools/lint.py:19-62 STEPS list, then lines 92-99 run boundaries.py, check_feature_coverage.py, check_ffmpeg_pin.py and check_doc_refs.py.
- L17 [other] The table lists only the workspace clippy run. lint.py also runs clippy with the features the workspace step leaves off: pg-gallery dhat-heap, pg-model specta, pg-app fault, pg-driver fault, pg-dbfile+pg-catalog instrumented and pg-desktop qt-thread-test. It also runs fmt and clippy on fuzz/Cargo.toml. The Notes cell also names only `[workspace.lints.clippy]`, but `[workspace.lints.rust]` (unreachable_pub, missing_docs, unsafe_code) is inherited the same way.
  - quote: `| `cargo clippy --workspace --all-targets --locked -- -D warnings`                                    | Lints `
  - evidence: tools/lint.py:23-44 (feature clippy steps), :49-50 (fuzz fmt and clippy). Cargo.toml:82-90 `[workspace.lints.rust]`.
- L19 [wrong-value] lint.py checks three separate workspaces' lockfiles: it also checks eval/png-decoders. It also checks the non-Rust lockfiles (uv.lock with `uv lock --check`, tools/lint/package-lock.json with `npm ci --dry-run`), which the table does not list.
  - quote: `| `cargo metadata --locked` on `fuzz/Cargo.toml` and `eval/jpeg-decoders/Cargo.toml`                  | Lockfiles of the two separate workspaces`
  - evidence: tools/lint.py:47,51,52 (fuzz, jpeg-decoders, png-decoders metadata) and :55-56 (uv lock --check, npm ci --dry-run; added in 84e85dbf).
- L20 [status-stale] missing_docs is enabled at warn, and clippy runs with -D warnings, so an undocumented public item fails the lint.
  - quote: ``missing_docs` is not enabled, so undocumented items pass.`
  - evidence: Cargo.toml:86-87 `missing_docs = "warn"` ('a missing doc fails it (AD-004)'). Added in f20e5643 (2026-11-22, 'every public item is documented').
- L21 [wrong-behavior] cargo deny is not in `just lint`. It is its own recipe, `just deny`, which CI runs as a separate retried step because it fetches the advisory database. That recipe checks four configs, not just deny.toml.
  - quote: `| `cargo deny check`                                                                                  | Licences, advisories, banned crates, sources               | Configured in `deny.toml`. Covers advisories, so `cargo-audit` is not needed.`
  - evidence: tools/lint.py STEPS has no deny step. Justfile:175-184 (`deny:` runs cargo deny with deny.toml, fuzz/deny.toml, eval/jpeg-decoders/deny.toml, eval/png-decoders/deny.toml; 'Not in `lint`'). .github/workflows/ci.yml:199-203 and :352-356. Moved out in b129e8b9 (2026-11-19).
- L23 [wrong-value] ruff is pinned in the `lint` dependency group of pyproject.toml, with hashes in uv.lock. tools/lint only pins markdownlint-cli.
  - quote: `ruff is pinned in `tools/lint` (its lockfile).`
  - evidence: pyproject.toml:67-71 (`lint = ["pyflakes==4.1.0", "ruff==0.17.6"]`). tools/lint/package.json has only markdownlint-cli. tools/check_lint_tools.py docstring. tools/lint/requirements.txt was retired in 8561ca80.
- L25 [other] boundaries.py now checks eight rules, not four: environment reads through pg-env, tracing_subscriber use, logging runtime calls, standard streams. lint.py also runs three more checks after it, which the table does not list: check_feature_coverage.py, check_ffmpeg_pin.py and check_doc_refs.py.
  - quote: `| `tools/boundaries.py`                                                                               | Crate layers, acyclic dev edges, re-exports, platform code | Runs after the steps above.`
  - evidence: tools/boundaries.py docstring rules 1-8 (5. Environment, 6. Subscriber, 7. Logging runtime, 8. Standard streams). tools/lint.py:95,97,99.
- L43 [status-stale] `just lint` now compiles dhat-heap and specta, and every other feature, with explicit clippy steps. A guard (check_feature_coverage.py) fails when any feature is not compiled. There are also more features than listed (instrumented, qt-thread-test). Only multi-feature combinations stay unchecked.
  - quote: `Clippy already compiles the `fixture`, `fault`, `testing` and `bench` features, because workspace crates enable them, but only in those combinations. No workspace crate enables `dhat-heap` (gallery) or `specta` (model), so clippy never compiles them.`
  - evidence: tools/lint.py:23-44 (dhat-heap, specta, fault, instrumented, qt-thread-test steps). tools/check_feature_coverage.py (ALLOWED is empty; run at lint.py:95; added 01951d60). crates/catalog/Cargo.toml and crates/dbfile/Cargo.toml (`instrumented`), crates/desktop/Cargo.toml (`qt-thread-test`).
- L35 [other] llvm-tools-preview is no longer just added by hand to one toolchain. It is a pinned component in rust-toolchain.toml, so rustup installs it on every machine and in CI and the container.
  - quote: `with `llvm-tools-preview` added to `nightly-2026-11-26` (2026-12-02; the 11-06 nightly it was first added to is uninstalled)`
  - evidence: rust-toolchain.toml:5 `components = ["clippy", "rustfmt", "rust-analyzer", "llvm-tools-preview"]`, added in 5b97f85e (2026-12-02). The component is present at ~/.rustup/toolchains/nightly-2026-11-26-x86_64-pc-windows-msvc/lib/rustlib/x86_64-pc-windows-msvc/bin/llvm-profdata.exe.
- L44 [contradiction] 'Needs nightly' reads as an obstacle, but the project's pinned toolchain is a nightly (lines 6-7 and rust-toolchain.toml), so that obstacle no longer applies. Line 22 makes the same point.
  - quote: `| `cargo-udeps`           | Unused dependencies, precise             | Low                 | Needs nightly. Machete already runs.`
  - evidence: rust-toolchain.toml:4 `channel = "nightly-2026-11-26"`.

**Owner decisions:**

- {"line":61,"question":"Is open decision 2 (enable clippy's pedantic or nursery groups, and which lints to allow) still open, or has CLIPPY_LEDGER.md replaced it by choosing lints one by one?","context":"The workspace already enables several pedantic lints individually (cast_lossless, cast_possible_truncation, cast_sign_loss, cast_possible_wrap, cast_precision_loss; Cargo.toml:113-121). docs/plans/CLIPPY_LEDGER.md Phases 5-14 decide lints one at a time, several marked 'decided'. Lines 53-54 and decision 2 could point to that ledger, or be dropped as superseded."}
- {"line":60,"question":"Should decision 1 still group cargo-hack with typos, now that check_feature_coverage.py makes sure every feature is compiled once?","context":"cargo-hack's priority (High) rested on dhat-heap and specta never being compiled, which is no longer true (tools/lint.py:23-44, tools/check_feature_coverage.py). What is left is the feature-combination (powerset) coverage. Its priority may need re-rating."}
- {"line":33,"quote":"Not yet checked with `cargo msrv verify`.","question":"Has `cargo msrv verify` been run against rust-version 1.89?","context":"A 1.89.0 toolchain is installed under ~/.rustup/toolchains (1.89.0-x86_64-pc-windows-msvc), which suggests an MSRV check may have been tried. No commit records one, and this read-only review could not confirm a run. Cargo.toml:9 asks for verification when the toolchain changes, and it changed in a5f48b78."}

## LIBRARY_FEATURES_PLAN.md 1-532

agent a23316e8c57e5e5c3

**Summary:** Lines 1-532 are mostly current as design text, with a few problems. §3.5 (culling flags) was built on 2026-12-05 as the verdict and fix mark, so the 'nothing is in the code' status and §3.5's decisions and storage are out of date. The note in §4.5 that there are 'no migrations yet / TO_2' is out of date: the catalog is at schema version 4. Several open checks (FTS5 in the fork, how the scanner treats sidecars) can now be answered from the tree. Five cross-references point to §12 where §16 is meant.

- L5 [status-stale] §3.5 (culling flags) has been built, as the verdict (none/reject/maybe/pick) and the fix mark, with rejects hidden by default. So 'nothing here is in the code yet' is no longer true, and the record header's commit (1d99ea4b) is earlier than that work.
  - quote: `Status: **design, not built.** Nothing here is in the code yet.`
  - evidence: Verdict plan commits 04baca89 through cb24baaa (2026-12-05 onward); crates/model/src/verdict.rs:9 (`pub enum Verdict`); crates/catalog/src/baseline.sql:101-110 (`verdicts`, `fixes` tables); crates/model/src/query.rs:347,377 (`hide_rejected`, default true); OPEN_ITEMS.md 'Catalog: verdict and fix mark' entry: 'built as the library plan's culling flags ... Resolved (2026-12-05)'.
- L103 [status-stale] There is now a fast way: the keys P (pick), X (reject), Q (maybe), U (clear) and E (fix) in the grid and viewer, and Up/Down in the viewer set pick/reject and move to the next file.
  - quote: `There is no fast way to mark a picture "pick" or "reject" while sorting a large import.`
  - evidence: VERDICT_FIX_PLAN.md 'Outcome' (keys and advancing); commits fa62809d, f5ce81fa, 954d366a (verdict keys, viewer Up/Down remap); 26450fa8 'Verdicts in the rating bar; the letter keys go' and 6a2f06b4 for the rating-bar buttons.
- L110 [wrong-value] The storage has been chosen and built. It is two tables, `verdicts(file_id, verdict 1..3, updated)` and `fixes(file_id, marked)`, not `file_flags` and not a column.
  - quote: `**Depends on:** nothing new. **Storage:** a `file_flags` table, or a column beside `file_ratings`.`
  - evidence: crates/catalog/src/baseline.sql:101-110
- L112 [status-stale] All three decisions are made and built. The keys are P/X/Q/U/E. Verdicts are catalog only and never written to a file. Rejects are hidden by default through `Query.hide_rejected`.
  - quote: `**Decide:** the keys; whether a reject is written to the file as `XMP:Rating` −1, which other programs read as a rating, or kept only in the catalog (proposed: catalog only); whether rejects are hidden by default (proposed: yes).`
  - evidence: VERDICT_FIX_PLAN.md 'Outcome (decided with the user)'; crates/model/src/query.rs:3 ('The reject hide (`hide_rejected`) ... filters by default'), :377 (`hide_rejected: true`).
- L207 [status-stale] Migrations now exist. The baseline is frozen at version 1 and every layout change is a migration. Three migrations (v2, v3 and v4) have been added, so the catalog is at schema version 4. PLAN.md §8 M2 now says this, and nothing is named `TO_2`.
  - quote: ``PLAN.md` §8 M2 says the schema has no migrations yet, and the next one would be `TO_2`.`
  - evidence: crates/catalog/src/schema.rs:95-102 (MIGRATIONS: v2_placeholder_marks, v3_deferred_ddl, v4_link_triggers_unsorted); crates/model/src/versions.rs:62 (`CATALOG_SCHEMA_VERSION: i64 = 4`); PLAN.md M2 'Status (2026-12-08): the baseline is frozen at version 1, and every change to the layout is a migration'. `git grep TO_2 crates` finds nothing.
- L154 [wrong-behavior] This can be answered, and the answer is no. The pinned fork's libsqlite3-sys leaves FTS5 out of the bundled SQLite when the `photo-gallery-defaults` feature is on, and the workspace turns that feature on. BOUNDED_MEMORY_PLAN records the same thing. The cross-reference is also wrong: the list of unverified claims is §16, not §12 ('Using the app').
  - quote: `The rusqlite fork is not in `vendor/`, so whether its bundled SQLite has FTS5 is not checked (§12).`
  - evidence: Cargo.toml:50 (rusqlite features include "photo-gallery-defaults"), Cargo.toml:175 (rev 6f5c6dab); the fork's libsqlite3-sys/build.rs at that rev, lines 344-353 ('FTS5 is not compiled into this feature's build ... A build that needs it (the names index) adds -DSQLITE_ENABLE_FTS5 through LIBSQLITE3_FLAGS'); docs/plans/BOUNDED_MEMORY_PLAN.md:43 and :310 ('Needs FTS5 in the fork (Pre-4): off in the feature build').
- L147 [wrong-behavior] The filter bar already has a typed search: a 'Name' text field ('contains') that filters the grid by part of the file name, in any case, through `Query.name` and `pg_contains`. What is missing is search across fields, not search by typing.
  - quote: `The facets filter; they do not search by typing.`
  - evidence: crates/desktop-search/qml/FilterBar.qml:505-521 (Caption ui-name, TextField placeholder ui-contains, onTextEdited: filters.editName); crates/model/src/query.rs:348-350 ('Part of the file name, any case'); crates/query/src/lib.rs:389 (`pg_contains(l.name, ?)`).
- L154 [contradiction] It does not mention that BOUNDED_MEMORY_PLAN already designs an FTS5 trigram name index for this name filter (`names.sqlite`, step 7.16, not started). §4.1's index would overlap with it.
  - quote: `**Depends on:** a full-text index. SQLite FTS5 is the likely choice. Substring matches inside paths need the trigram tokenizer.`
  - evidence: docs/plans/BOUNDED_MEMORY_PLAN.md:1945-1949 ('7.16 Name index ... The names.sqlite FTS5 trigram file (contentless, detail=none)'), :310 (7.16 Not started).
- L268 [wrong-behavior] A grep of crates/ for 'sidecar' now also finds the log's run-file liveness sidecar (`<start>-<pid>.live`) and mentions in the spill and platform crates. It is still true that none of them is a metadata sidecar.
  - quote: `A grep of `crates/` finds only the catalog's own `-wal`, `-shm` and `-journal` files.`
  - evidence: git grep -l -i sidecar HEAD -- crates: adds crates/log/src/pipeline/file.rs (:1 'its liveness sidecar `<start>-<pid>.live`'), crates/desktop-library/src/log_model.rs, crates/spill/src/{dir,scratch}.rs and crates/platform/src/live.rs, none of which were there at 1d99ea4b.
- L269 [wrong-behavior] This can be answered: the scanner keeps only folders and files whose extension is in the media table, so `.xmp`, `.json` and `.AAE` files are ignored and get no row. The cross-reference should also be §16 (claims not yet verified), not §12.
  - quote: `How the scanner treats `.xmp` and `.json` files is not read (§12).`
  - evidence: crates/scan/src/walk.rs:214-218 (`let ext = ... Ext::of_name_bytes(...)`; `keep = (e.folder && ...) || ext.is_some()`; else `Kept::Ignored`); crates/model/src/media.rs:24-44 (EXTENSIONS lists only jpg..tiff and video extensions).
- L222 [broken-link] Wrong section reference. §12 is 'Using the app'. The list of unverified claims, which has the gazetteer item, is §16.
  - quote: `Check the exact licence and the attribution text before bundling (§12).`
  - evidence: Doc line 1045 '## 16. Claims not yet verified', line 1054 '**Gazetteer:** the GeoNames licence ... (§4.6)'; line 848 '## 12. Using the app'.
- L376 [broken-link] Wrong section reference. The unmeasured costs, including 'the face pass's throughput (§6.1)', are listed in §16, not §12.
  - quote: `The faces per second on this GPU, and the share of decode time for 70M images, need a measurement before the pass is planned (§12).`
  - evidence: Doc lines 1057-1058 (§16 'Costs, not measured: ... the face pass's throughput (§6.1)').
- L416 [broken-link] Wrong section reference. 'The size of an edit copy (§7.1)' is listed in §16, not §12.
  - quote: `**Cost:** each edit is a full-size copy on disk. This needs a measurement on the library (§12).`
  - evidence: Doc line 1057 (§16 'Costs, not measured: the size of an edit copy (§7.1)').
- L28 [status-stale] The inbox bell icon is built: the status bar's inbox button is a bell with the unread count. Taskbar progress now has its own plan, TASKBAR_PROGRESS_PLAN.md (not built).
  - quote: `- Taskbar progress, window size and position, status-line text, inbox bell icon (`OPEN_ITEMS.md`).`
  - evidence: Commit f1b83fe3 'Status bar: the inbox button shows a bell' (2026-12-04); crates/desktop-shared/qml/StatusBar.qml:153; docs/plans/TASKBAR_PROGRESS_PLAN.md (record 75417518, 'Not built').
- L340 [other] The 'flag' of §3.5 was built as two separate marks, the verdict (reject/maybe/pick) and the fix mark. A field list that says 'flag' no longer names a real field.
  - quote: `- Copy a chosen set of fields from one file (rating, flag, tags, albums) and paste them onto the selection.`
  - evidence: crates/catalog/src/baseline.sql:101-110 (`verdicts`, `fixes`); crates/model/src/query.rs:341-343 (`fix`) and VerdictFilter at :141.

**Owner decisions:**

- {"line":101,"question":"Now that §3.5 is built as the verdict and fix mark, should it be cut to a pointer to VERDICT_FIX_PLAN.md (and moved to §2, 'Already planned elsewhere'), and should 'culling flags (§3.5)' come out of the §15 order of work?","context":"VERDICT_FIX_PLAN.md says it 'Supersedes the none/pick/reject proposal in LIBRARY_FEATURES_PLAN.md §3.5', and OPEN_ITEMS marks it Resolved (2026-12-05). §15 (line 1033) still lists culling flags as work to do. One open point from the build affects this plan's §9.2 and §13.2 per-user data: `replace` drops verdicts and fixes on a same-name reuse (OPEN_ITEMS).","line_end_hint":""}
- {"line":129,"question":"Should hidden items (§3.7) build on the reject hide that already exists (`Query.hide_rejected`, the hidden count, 'show rejected too'), or stay a separate per-file flag with its own 'show hidden' toggle?","context":"The verdict build added a hide-by-default rule in the query layer (`condition_without` in crates/query/src/lib.rs, `hides_rejected()`), with known exceptions such as folder-tree counts staying totals. §3.7 proposes a second, independent hidden flag that would need the same plumbing.","line_end_hint":""}
- {"line":145,"question":"Should §4.1's text search use the `names.sqlite` FTS5 trigram index that BOUNDED_MEMORY_PLAN 7.16 plans for the name filter, or have a separate index over paths, tags, captions and camera fields?","context":"Both need FTS5, which is not compiled in today (the fork's photo-gallery-defaults feature leaves it out). Building one index or two affects the catalog size (CATALOG_SIZE_PLAN) and the 70M memory rule.","line_end_hint":""}

## GUI_THREAD_PLAN.md 432-1076

agent a0fca1559a400a67b

**Summary:** Lines 432-1076 are heavily stale. The 2026-12-05 split moved most desktop paths into area crates. The CLI is gone. The point lane, the R10 type moves, the begin_scan root check and the lease check are already built. Off-GUI window writes, the staged batched removal, per-volume job lanes and constant-cost preparation marks have overturned many "today" statements the design rests on.

- L478 [wrong-behavior] Today's failure handling differs. A failed listing keeps the shown photos when the same folder is refreshed, shows none for any other listing, and sets listingFailed. A failed first tree read installs no tree, sets `failed` and emits `loaded(true)`. A failed tree read after a tree is shown keeps that tree. Failed facets are `Read::Failed`: a failed mark shows and the last totals stay. The files have also moved to the area crates.
  - quote: `a failed listing the empty list (`gallery/model.rs:104-108`); a failed tree the empty tree, which still emits     `loaded`, because the start gate waits for it (`folders.rs:180-193`, `crates/client/src/controller/start.rs`);     failed facets the default facets (`filters.rs:162-175`).`
  - evidence: crates/desktop-gallery/src/gallery/model.rs:396-406 (apply_failed); crates/desktop-library/src/folders.rs:212-244 (apply: `None if self.shown => return`, first failure `set_failed(true); loaded(true)`); crates/desktop-search/src/filters.rs:273-287 (apply_facets with Read<Facets, ()>)
- L469 [status-stale] The grid now does this for every edit, not just turns. It tracks each file rated, turned or marked while a list loads (`Grid.edited`, `edited_in`). It then returns `Arrival::Reloading` with those ids, and they are read again on the point lane before the list is shown. The cited turn helpers have also moved.
  - quote: `This generalizes what the grid does today for turns     (`note_turns_written`, `take_turned` and `refresh_turned`, `crates/client/src/grid.rs:345-354`,     `desktop/src/gallery/model.rs:158-160`)`
  - evidence: crates/client/src/grid.rs:155-167 (Arrival::Reloading), :203-206 (edited, turned), :437-470 (arrive, edited_in), :598-650 (turn helpers); crates/desktop-gallery/src/gallery/model.rs:182-234 (apply/arrived/reloaded via app::get().point().entries), :277-279
- L446 [renamed-or-moved] These files are no longer under crates/desktop/src. The 2026-12-05 desktop split moved them, and they now track the newest request with `Revisions`/`Ticket` rather than a generation. The other R2 paths are also stale: grid.rs:285-288 (the hold), gallery/model.rs:122-126 (release), gallery/model.rs:146 (forget_details) and gallery/items.rs:184-193 (info line).
  - quote: `its generation is the newest asked for (`folders.rs:174-199`, `filters.rs:154-183`)`
  - evidence: git log --diff-filter=D: 1aa9ab10 (2026-12-05) deleted crates/desktop/src/{folders,filters}.rs and gallery/*; now crates/desktop-library/src/folders.rs:184-244, crates/desktop-search/src/filters.rs:251-287, crates/client/src/grid.rs:437-442, crates/desktop-gallery/src/gallery/model.rs:160-180 and :252, crates/desktop-gallery/src/gallery/items.rs:270-293
- L481 [wrong-behavior] A failed details read does change something. It is stored as `(file, None)`, and the info line then reads "details unavailable". A failed roots read does keep the list, as the doc says.
  - quote: `A failed entry, details, views or roots read changes     nothing.`
  - evidence: crates/desktop-gallery/src/bridges/gallery_state.rs:~262-270 (observe(...).flatten() delivered as None); crates/desktop-gallery/src/gallery/model.rs:408-425 (details_read stores (file, details)); crates/desktop-gallery/src/gallery/items.rs:286-291 (Detail::Unavailable -> ui-details-unavailable)
- L499 [contradiction] R3a says the command-line tool was removed, yet the range still treats it as a live second writer in several places. Line 502 says "The tool keeps writing the catalog itself", line 530 "A command-line pass commits every second or two", line 602 "the command-line tool holds the lock", line 725 has a row for it, line 729 counts calls in `cli`, and lines 749-750 say "a lock held by the command-line tool". The other process is now another app instance or the developer-only pg-driver, which opens the whole App over its own home.
  - quote: `as the command-line tool did until it was removed: scan, import, remove, the marks that make files pending   import, borders, thumbs and the write-back.`
  - evidence: dce78ba0 (2026-11-25) "Headless driver replaces the CLI" deleted crates/cli/src/lib.rs; crates/driver/src/lib.rs:1-7, :195-213 (App::open); tools/crate-layers.txt has no cli line
- L725 [missing-path] crates/cli no longer exists. The driver reaches the catalog through `App::open`, which calls `pg_library::open_catalog`.
  - quote: `| the command-line tool                     | `pg_library::open_catalog`, `crates/cli/src/lib.rs:136``
  - evidence: git ls-files crates/cli -> nothing; dce78ba0 deleted crates/cli/src/lib.rs; crates/driver/src/lib.rs:213 App::open; crates/app/src/app.rs:163
- L728 [wrong-value] The counts are out of date: `cli` no longer exists, `driver` is new, and every other crate's count has changed.
  - quote: `the calls to `Catalog::open`, `prepare` or `open_catalog`, tests included, number about 30 in `library`, 8 in `app`, 4 each in `cli`, `scan`, `thumbs` and `bench`, and 2 in `writeback`; `pg-catalog` itself has about 90`
  - evidence: git grep -n "Catalog::open\|Catalog::prepare\|open_catalog\|Catalog::preparing" -- crates | per-crate counts: catalog 217, library 77, bench 16, driver 15, app 12, scan 12, writeback 9, thumbs 4
- L547 [wrong-value] The key format has changed. It is now `pg_model::image::ImageKey`, formatted `<id>@<mtime>.<turns>.<pending_turns>.<content_gen>`, and it is built in the desktop-gallery crate. `Entry::aspect` has also moved.
  - quote: `` The image key is `<id>@<mtime>.<rotation>.<pending_turns>`     (`desktop/src/gallery/items.rs:41-46`) ``
  - evidence: crates/model/src/image.rs:61-68 (write!(f, "@{}.{}.{}.{}", mtime, turns, pending_turns, content_gen)); crates/desktop-gallery/src/gallery/items.rs:77-98; crates/model/src/grid.rs:179 (fn aspect)
- L552 [wrong-behavior] The column is `files.turns` (`Entry.turns`), not `files.rotation`. Also, today a turn does not wait for `queue_rotation` to commit: the press goes into the item's `pending_turns` at once, before the write, which then runs on the window-writes worker. The cited file has moved.
  - quote: `At the ack, the stored entry holds the queued turn (`rotation` is `files.rotation`     and `pending_turns` is the queued `file_writes` value, `crates/catalog/src/browse/read/grid.rs:26-27`, `:68-69`),     the key changes, and every view turns, as today after `queue_rotation` commits     (`desktop/src/gallery/edits.rs:27-47`).`
  - evidence: crates/catalog/src/browse/read/grid.rs:27 (`f.turns, coalesce(w.value, 0)`), :117-118; crates/desktop-gallery/src/gallery/edits.rs:24-46 (rotate: press, pending_turn(id, turns, true), then worker::run)
- L569 [missing-symbol] There is no `edit_failed` any more. A failed edit is reported by `edit_outcome`, which calls `app::observe` with `Op::Edit` and posts `Notice::EditFailed`.
  - quote: `The user is told as today, by the edit's failure notice (`edit_failed`,     `desktop/src/gallery/edits.rs:27-30`).`
  - evidence: crates/desktop-gallery/src/gallery/edits.rs:363-369 (edit_outcome); git grep edit_failed -> no match in crates
- L577 [status-stale] This was fixed. Today the toggle reads `mark_target`: the last border mark queued for the file, or else the stored mark. A second toggle while the first is pending therefore undoes it. The fix mark works the same way (`fix_target`). The other R4 reader citations are also stale: items.rs:109/:130, model.rs:54, edits.rs:120-121, model.rs:266-272/:297/:324, and gallery/state.rs:97, whose file is deleted.
  - quote: `the border toggle, which reads the mark to decide what to send (`shell.rs:486-488`, `gallery/edits.rs:98`): from       the stored entry, a second toggle while the first is pending would send "mark" again;`
  - evidence: crates/desktop-gallery/src/gallery/edits.rs:210-224 (set_border_marked uses mark_target/queue_mark), :259-268 (fix_target); crates/desktop-gallery/src/bridges/gallery_state.rs:281-292, :215 (entry); crates/desktop-gallery/src/gallery/items.rs:148, :201-208; model.rs:428-455 (refresh_derived); 9c0e59b3 deleted crates/desktop/src/gallery/state.rs
- L597 [wrong-behavior] Removal is now staged. On `Begun::Started` the Library object re-reads the roots on the point lane, but it emits `scanned()` only when the library is not running. Otherwise the removal job hides the files and publishes `Change::Scanned`, and the pump answers that. A removal also carries the expected location: `begin_removal` refuses (`Begun::Changed`) when the row now names another folder, so the wrong-folder risk described at lines 590-592 is already guarded. The file has moved.
  - quote: `On a removal's ack the `Library` object updates the roots and then emits `scanned()`, as it does today on success       (`desktop/src/library.rs:231-234`), which reloads the tree and the grid.`
  - evidence: crates/desktop-library/src/library.rs:443-492 (ask_remove keeps id and path; remove_folder_at); crates/app/src/library.rs:754-783 (remove_folder: begin_removal, park_removal, stop_scans_under, wake_removals)
- L590 [renamed-or-moved] The QML and Rust files have moved in the desktop split. This also applies to FolderAlreadyAdded (desktop/src/library.rs:215-217) and to the empty-state texts (Main.qml:562, GalleryGrid.qml:97, LibraryPanel.qml:60-64).
  - quote: `The library panel lists `library.roots` (`LibraryPanel.qml:46-57`), and a     removal maps its row to `root_ids[row]` (`desktop/src/library.rs:96`, `:227`).`
  - evidence: crates/desktop-shared/qml/LibraryPanel.qml:15-16, :74, :103; crates/desktop-library/src/library.rs:152-153, :432-434, :446-455; crates/desktop/qml/Main.qml:712; crates/desktop-gallery/qml/GalleryGrid.qml:177
- L605 [wrong-behavior] `SETTINGS` no longer contains `PRAGMA busy_timeout`. `apply_settings` sets the timeout through rusqlite's `conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)` before running `SETTINGS`. That call still replaces a busy handler, so the handler must go after `apply_settings`.
  - quote: `It is     installed after `SETTINGS`, because `PRAGMA busy_timeout` replaces it (`crates/catalog/src/schema.rs:133-134`; so     does `Catalog::set_busy_timeout`, `core.rs:190`).`
  - evidence: crates/catalog/src/schema.rs:151-160 (apply_settings: conn.busy_timeout then execute_batch(SETTINGS)); crates/catalog/src/core.rs:183 (set_busy_timeout)
- L635 [renamed-or-moved] `check_folder` now lives in crates/scan/src/run.rs; scan's lib.rs is 92 lines. Several other claims here are stale too. `add_folder` is at folders.rs:38-49 and serves the app and pg-driver; there is no CLI. `add_root` now also refuses while an overlapping removal is unfinished (`RemovalPending`). Today the add, probes included, already runs on its own "add folder" thread, not the GUI thread.
  - quote: `Normalize and the NTFS checks (`check_folder`,     `crates/scan/src/lib.rs:281-283`, which calls `refusal::check_root`) run first`
  - evidence: crates/scan/src/run.rs:36-38; crates/library/src/folders.rs:38-49; crates/catalog/src/roots.rs:141-169 (overlapping_marker -> Error::RemovalPending); crates/desktop-library/src/library.rs:397-410 (std::thread::Builder::new().name("add folder")); crates/driver/src/lib.rs:251
- L645 [wrong-value] An add can now fail in more than three ways: normalize, `check_folder`, `NoStableIdentity` (no volume in the mount table, after the drives are re-read and the add retried), `RemovalPending` from `add_root`, and catalog errors.
  - quote: `of today's three refusals, the two that come from normalize and `check_folder` are found by the probe and     never reach an ack`
  - evidence: crates/library/src/folders.rs:38-49; crates/app/src/library.rs:657-680 (NoStableIdentity reread/retry, finish_removals_here on refusal); crates/catalog/src/roots.rs:145-148
- L649 [wrong-behavior] Removal is now a staged, batched process. Step A, `begin_removal`, is one transaction that takes the root and its leases and makes a `root_removals` marker. Then `hide_pages` marks the files missing in batches, and `drive_removals` deletes them in SWEEP_BATCH transactions; files with recorded writes are kept. The app calls `begin_removal(id, expected)`, then `park_removal`, `stop_scans_under` and `wake_removals`. `Runner::folder_removed` no longer exists. `remove_root` (roots.rs:223) now runs these steps to the end in one call.
  - quote: `*Removing a folder.* One command, one transaction (`remove_root`, `crates/catalog/src/roots.rs:58-72`), which     deletes the root row, sets `missing = 1` over the folder's files, and cascades the root's notices and folder-ledger     rows by foreign key. Today `remove_folder` reads the roots in a separate statement first     (`crates/app/src/library.rs:315-322`) and passes the root's path to `Runner::folder_removed`, which stops a scan     under it.`
  - evidence: crates/catalog/src/removal.rs:1-20 (steps A-E), :140 (begin_removal); crates/catalog/src/roots.rs:216-234; crates/app/src/library.rs:754-783; crates/library/src/runner.rs:226 (stop_scans_under); git grep folder_removed -> none
- L654 [stale-commit-or-date] The doc still presents this figure as current, but it measured the old single-transaction `remove_root` UPDATE. The command's transaction is now `begin_removal`, and the bulk work runs in batched transactions of the removal job. The same figure is repeated in the transaction table (line 852).
  - quote: `The measured cost is 2.3 to 3.6 s for the     189,519-file root and 0.9 to 1.0 s for the 41,293-file root (debug, one machine; not measured in release). Every     write queued during it waits for it; none fails. A rating made then stays pending for that long.`
  - evidence: crates/catalog/src/removal.rs:5-20; crates/catalog/src/types.rs:144 (SWEEP_BATCH = 1000)
- L658 [wrong-behavior] Today the roots are read on the point lane, and the scans are recorded (a catalog write) and queued by `scan_roots` on the window-writes worker, not on the GUI thread.
  - quote: `until Part 5 the GUI thread queues them itself when the read arrives, as it does today.`
  - evidence: crates/desktop-library/src/library.rs:494-538 (app::get().point().roots, then pg_desktop_core::worker::run(scan_roots)); crates/app/src/library.rs:859-871
- L663 [status-stale] This check has already been built. `begin_scan` refuses with `Error::RootRemoved` inside its write transaction when no library folder covers the folder, and `folder_removed` has been replaced by `stop_scans_under`.
  - quote: ``begin_scan` does not check the folder (`crates/catalog/src/roots.rs:79-100`). It gains the check, inside its     transaction: when no root is the folder or contains it, it refuses`
  - evidence: crates/catalog/src/roots.rs:247-255 (`if covering_root(&tx, rules, root)?.is_none() { return Err(Error::RootRemoved { .. }) }`)
- L681 [status-stale] These moves are done. `Facets`, `InboxEntry`, `InboxCounts`, `FailedFile`, `FailedFolder`, `FolderFailure`, `Change`, `Cause`, `WriteError` and `ThumbCap` are all in pg-model. `reexport.rs` was deleted, and boundaries.py has no allowlist entry for it. What is left: `Catalogs`, `Reading`, `Views`, `Edit`, `LibraryService` and `Session` are still `pub use` in pg_app.
  - quote: `The catalog data types the front end needs move to `pg-model`, which every crate may depend on:   `Facets`, `pg_catalog::inbox::Entry` (aliased `InboxEntry` in `crates/app/src/reexport.rs:10`), `FailedFile`,   `FailedFolder`, `FolderFailure`, and the listing and inbox data.`
  - evidence: crates/model/src/{facets.rs:11, inbox.rs:65,76, ledger.rs:10,38,57, job.rs:10,28, write.rs:135, cache.rs:6}; 8e96dbd4 (2026-11-23) deleted crates/app/src/reexport.rs; crates/app/src/lib.rs:36-48
- L685 [status-stale] This is already done. reexport.rs was deleted in 8e96dbd4, and `Change`/`Cause` (crates/model/src/job.rs), `WriteError` (model/write.rs), `ThumbCap` (model/cache.rs) and `InboxCounts` (model/inbox.rs) are already in pg-model.
  - quote: ``reexport.rs` is removed with its allowlist entry in   `tools/boundaries.py` (line 35). The other items that file passes to the front end move to `pg-model` too: `Change`   and `Cause` (from `pg_jobs`), `WriteError` (`pg_writeback`), `ThumbCap` (`pg_thumbcache`) and `InboxCounts`   (`pg_catalog`).`
  - evidence: git log --diff-filter=D -- crates/app/src/reexport.rs -> 8e96dbd4 2026-11-23; tools/boundaries.py lines 25-40 have no such entry
- L700 [status-stale] The point lane already exists: a FIFO thread with its own read connection that keeps its page cache and answers every request. It serves file_path, stamp_of, find_by_stamp, roots, entries and removals, and App::open makes the start reads on it. Its requests do not run in a revision snapshot. Part 3's bullet at line 936 and its point-lane conversions are partly built.
  - quote: `| 3    | the read side: reads that return their revision, the point lane, R2, the change payloads, startup |`
  - evidence: crates/app/src/point.rs:1-12 (module doc), :207-252 (methods); added in 3ee33730 (2026-11-28); crates/app/src/app.rs:12-13, :170, :196
- L714 [wrong-behavior] The job is no longer one thread holding one connection between rounds. A coordinator plans per-volume lanes, and each lane runs its own rounds on its own connections. It also starts a crop thread and a removal job, and upgrade steps run as batches. Each of these is a separate in-process writer.
  - quote: `| the job's connection, kept between rounds | `round`, `crates/library/src/runner.rs``
  - evidence: crates/library/src/coordinator.rs:1-11 (coordinator, lanes, crop thread); git ls-files crates/library/src: coordinator.rs, lane.rs, lanes.rs, removals.rs; crates/catalog/src/upgrade.rs:1-12
- L722 [wrong-value] The window's writes have changed. `Edit` now has rate, set_border_mark, set_verdict and set_fix. `Views` has save_listing, save and delete. `LibraryService` has add_folder, remove_folder (begin_removal), turn (queue_rotation), scan_roots/record_scans and discard_removal. All of them run on the `window-writes` worker or the "add folder" thread, not on the GUI thread.
  - quote: `| the GUI's pool writes                     | `crates/app/src/edit.rs:29`, `:36`; `views.rs:42`, `:52`, `:57`; `library.rs:300`, `:315`, `:338``
  - evidence: crates/app/src/edit.rs:29-49; crates/app/src/views.rs:69-99; crates/app/src/library.rs:637, :709-714, :760, :813, :862, :876; crates/desktop-core/src/worker.rs:1-6
- L710 [other] The table leaves out sites that now open connections or write. These are the point lane's read connection, the upgrade steps (each batch its own transaction), the removal job's batches, the mount watch's volume naming (`name_volume`), scan requests (`request_scan`), and `pg_crop::cut`'s `borders_cut`.
  - quote: `**Every site that opens a connection or begins a write transaction:**`
  - evidence: crates/app/src/point.rs:1-3; crates/catalog/src/upgrade.rs:1-12; crates/catalog/src/removal.rs:5-20; crates/catalog/src/roots.rs:178-191 (name_volume, write_transaction); crates/app/src/library.rs:709-714; crates/crop/src/lib.rs:762
- L727 [wrong-behavior] `pg_crop::save` still only reads (now at lib.rs:289-300), but the crop thread also runs `pg_crop::cut`, which cuts borders from originals. `cut` writes the catalog through `borders_cut`.
  - quote: `Crops are not in the table: `pg_crop::save` only reads the catalog (`crates/crop/src/lib.rs:68-78`).`
  - evidence: crates/crop/src/lib.rs:649-660 (cut), :762 (catalog.borders_cut(job.id, after)); crates/library/src/coordinator.rs:8-10 (crop thread saves crops and cuts borders)
- L732 [wrong-behavior] The premise is out of date: the window's writes no longer block the GUI thread. Ratings, turns, border marks, verdicts, fix marks, saved views, the session and the prefs run on the `window-writes` worker, and results come back through `pump::deliver`. The add runs on its own thread. So "the GUI behaves as today after Part 1" (line 744) would make the GUI wait where today it does not. Line 741 is also stale: "An add's probes stay ... on the GUI thread".
  - quote: `**The GUI's writes, until Part 4.** The GUI's calls keep their signatures. Each sends its command to the command thread with a 5 s deadline as its stop, and waits on the GUI thread for the reply`
  - evidence: crates/desktop-core/src/worker.rs:1-6, started at crates/desktop/src/lib.rs:233; crates/desktop-gallery/src/gallery/edits.rs:36, :146, :180, :226, :270 (worker::run); crates/desktop/src/shell.rs:136-186, :564-577; crates/desktop-library/src/library.rs:397-410
- L755 [wrong-behavior] Preparation now writes all version marks in one transaction (`upgrade::begin_marks`) whose cost does not depend on the library. Each moved mark starts an Upgrade step, and the step then runs as key-ordered batches, each its own transaction. `set_mark` is `#[cfg(test)]`, and `set_import_version`/`mark_unheld_missing` are now called only from tests. `prepare` lives in open.rs. So the claim that a second process can hold the lock for seconds is stale.
  - quote: ``Catalog::prepare` writes today, each in its own immediate transaction: `mark_unheld_missing` and the import, borders, thumbs and taken-zone marks (`crates/catalog/src/core.rs:115-119`).`
  - evidence: crates/catalog/src/open.rs:388-394 (begin_marks); crates/catalog/src/upgrade.rs:1-8, :225-248; crates/catalog/src/lifecycle.rs:195-198 (#[cfg(test)] fn set_mark); git grep mark_unheld_missing( -> only upgrade.rs:994 test
- L810 [status-stale] `set_mark` is now test-only and no longer backs the preparation's marks.
  - quote: `- `set_mark` (`crates/catalog/src/lifecycle.rs:179`), which opens its own immediate transaction. It backs the   preparation's marks, and rewrites `files.pending`, `seq` and `analysis.taken`;`
  - evidence: crates/catalog/src/lifecycle.rs:195-198 (#[cfg(test)] fn set_mark); crates/catalog/src/upgrade.rs:225-248
- L798 [wrong-behavior] Several listed writes now begin their own transaction rather than running on a bare connection: `set_border_mark`, `save_view`, `delete_view`, `drop_gone_write`, `retry_write_copies` and `record_write_temp` (durable transactions), and `record_failures`/`clear_failures` (write_transaction). They still need converting to take the writer's transaction, but "bare connection" is wrong for them. Still bare: `write_failed`, `finish_scan`, `save_session_listing` (`put_session`), and the lease's renew/release. `mark_ledger_read_on`/`dismiss_ledger_on` are in ledger.rs, called at catalog/src/inbox.rs:312, :343, :364.
  - quote: `These run on a bare connection today and are converted:`
  - evidence: crates/catalog/src/borders.rs:70-80; crates/catalog/src/browse/views.rs:28-45; crates/catalog/src/queue.rs:275-290, :415-448; crates/catalog/src/ledger.rs:157-215, :491, :503; crates/catalog/src/listing.rs:50-57; crates/catalog/src/roots.rs:300-307; crates/catalog/src/scan_lease.rs:72-74, :101-115
- L772 [status-stale] This is built. Every write transaction of a walk begins with `HeldLease::hold`, which must find the lease. If the lease is gone, the transaction writes nothing and fails with `RootRemoved` or `LeaseLost`. `ScanLease` itself has moved to scan_lease.rs. Its `Drop` still releases, and `release()` also exists as an explicit call.
  - quote: ``renew` already detects a lost lease (`scan/src/lib.rs:600-606`), but the per-batch heartbeat ignores its row   count (`crates/catalog/src/writers.rs:83`), so a batch can commit after expiry. The heartbeat checks the count inside   the transaction and rolls the batch back when the lease is gone.`
  - evidence: crates/catalog/src/scan_lease.rs:24-32, :70-84, :101-105; crates/catalog/src/roots.rs:334-336, :359-360; crates/catalog/src/writers.rs:574
- L763 [renamed-or-moved] `ScanLease` is now in its own module, and the renewal interval is in the scan crate's pace module. The `Drop` cited as core.rs:293-297 is at scan_lease.rs:101-105. The renewal and release cited as core.rs:264-271 and :302-308 are at scan_lease.rs:72-84 and :109+.
  - quote: ``ScanLease` holds `&mut Catalog` and derefs to it (`crates/catalog/src/core.rs:247-291`); the walk reads and writes through it. It guards against other processes and crashed walks, with a 60 s expiry renewed every 20 s (`crates/catalog/src/types.rs:89`, `crates/scan/src/lib.rs:142`)`
  - evidence: crates/catalog/src/scan_lease.rs:32-105; crates/catalog/src/types.rs:152 (SCAN_LEASE_SECS = 60); crates/scan/src/pace.rs:20 (RENEW_EVERY = 20 s); crates/scan/src/lib.rs is 92 lines
- L816 [missing-symbol] `copy_tables` no longer exists; only a test oracle `copy_tables_oracle` remains. The rebuild is now a resumable state machine (`Run`, with per-table copy steps and `copy_meta`). The same stale symbol is used at line 873.
  - quote: `What stays outside the writer: the rebuild's `copy_tables` (`crates/catalog/src/rebuild.rs:186`), which fills a replacement file under the exclusive hold before the writer exists;`
  - evidence: crates/catalog/src/rebuild.rs:179 (rebuild), :1519-1535 (per-table steps), :1606-1620 (copy_meta), :2200 (copy_tables_oracle, test)
- L873 [renamed-or-moved] The `meta` carry is now done by `copy_meta`, which copies the old file's keys that the new file also has, except `path_rules`, `vacuum_owed` and `key_version`.
  - quote: ``copy_tables` already carries a `meta` key that both files have   (`crates/catalog/src/rebuild.rs:205-209`)`
  - evidence: crates/catalog/src/rebuild.rs:1606-1620
- L822 [wrong-value] The counts and locations have changed. The memory branches cited in core.rs (:68-69, :92-93, :104, :124, :136) are now mostly in open.rs (`prepare`'s `memory` flag and `open_for`), and in core.rs's `Reader`/`file()`.
  - quote: `About 30 sites open a `:memory:` catalog (most in `catalog`, 2 in `scan`, 1 in `bench`), among them   the shared fixture (`crates/catalog/src/test_support.rs:33`).`
  - evidence: git grep -n ":memory:" -- crates/catalog | wc -l -> 57; outside catalog -> 4; crates/catalog/src/test_support.rs:70; crates/catalog/src/open.rs:96, :105, :212-218, :296, :387, :408; crates/catalog/src/core.rs:93-200
- L848 [renamed-or-moved] Several sizes in the table now live elsewhere. The scan batch is in scan/src/pace.rs and the bound test is in scan/src/tests.rs. The borders batch is `pg_catalog::PASS_BATCH`. The thumbs ledger batch is in thumbs/src/pending.rs, and `LEDGER_EVERY` is at thumbs/src/lib.rs:160. `mark_missing` is SWEEP_BATCH in types.rs. The values themselves still hold.
  - quote: `| scan batch                                  | 10,000 entries, and a larger folder is one batch (`crates/scan/src/lib.rs:136-138`) | not measured; the test's bound is 3 s in debug (`:1306`)`
  - evidence: crates/scan/src/pace.rs:8-10 (BATCH = 10_000); crates/scan/src/tests.rs:905-926 (HOLD_BOUND 3 s); crates/catalog/src/lib.rs:24 (PASS_BATCH = 500); crates/thumbs/src/pending.rs:90 (BATCH = 200); crates/thumbs/src/lib.rs:160; crates/catalog/src/types.rs:144 (SWEEP_BATCH = 1000)
- L853 [wrong-value] Preparation no longer rewrites every file row: `begin_marks` is one constant-cost transaction. The row work happens in Upgrade-step batches of at most BATCH_ROWS (4,096) rows each. The `remove_root` row (line 852, "one UPDATE over the folder") is also stale, since removal now runs in SWEEP_BATCH batches.
  - quote: `| the preparation's marks, in another process | every file row, twice                                                               | seconds; not measured`
  - evidence: crates/catalog/src/upgrade.rs:3-8, :53-54 (BATCH_ROWS = 4096), :225-248; crates/catalog/src/removal.rs:9-17
- L860 [renamed-or-moved] The refusal is now in open.rs: `open_for` checks the version against current, and `prepare` refuses through `classify`. The migration's single transaction (schema.rs:401-435) is now `bring_to` at schema.rs:189-260.
  - quote: `An older build refuses a newer schema (`crates/catalog/src/core.rs:75-81`, `:143-148`)`
  - evidence: crates/catalog/src/open.rs:117-122, :267-277; crates/catalog/src/schema.rs:189-260
- L945 [wrong-behavior] Today's post-write code differs. `rotate` adds the press to `pending_turns` before the write, and `turn_done` takes it back if the write is refused. Ratings, verdicts, border marks and fix marks change the entry only when the worker's result is delivered. A view change re-lists the names on the worker (`change_views`). A removal emits `scanned()` only when the job is not running. The success resolves it names (`resolved_part("edit-failed", ...)`, `resolved_part("views-failed", ...)`, `resolved("session-not-saved")`) no longer exist: success clears a failure through `app::observe`/`observe_in` with an `Op`.
  - quote: `Today that code changes the grid itself: `rotate` adds the turn to     `pending_turns` (`gallery/edits.rs:36`), and the other calls edit the entry, forget the details, re-read the views     and the roots, and emit `scanned()` after a removal.`
  - evidence: crates/desktop-gallery/src/gallery/edits.rs:24-61, :141-297, :363-369; crates/desktop/src/shell.rs:199-207, :561-577; crates/desktop-core/src/app.rs:40-70; git grep resolved_part -> no match
- L954 [status-stale] No synchronous re-reads are left. `fresh_entry` no longer exists. `Grid::arrive` returns `Arrival::Reloading` with the edited files, which are read on the point lane. `RefreshTurned` asks the reader session (`Kind::Entries`) off the GUI thread (`request_turned`).
  - quote: `*The synchronous re-reads go.* `fresh_entry` in `Grid::arrive` is removed: the reply applied as an ack, and the     notes, cover the edits made while a list loaded. The one in the controller's `Command::RefreshTurned`     (`desktop/src/gallery/edits.rs:58`) is removed too`
  - evidence: git grep fresh_entry -> none; crates/client/src/grid.rs:155-167, :437-470; crates/desktop-gallery/src/gallery/model.rs:182-234; crates/desktop-gallery/src/gallery/edits.rs:91-114
- L958 [wrong-behavior] Today the line does not drop to the rating symbol. While details are read it shows a "loading" text, and when a file has none it shows "details unavailable". Details are read off the GUI thread through the reader session (`Kind::Details`).
  - quote: `While its details are on the way, the selection's line shows     what it shows today without details: the rating symbol alone.`
  - evidence: crates/desktop-gallery/src/gallery/items.rs:268-293 (Detail::Loading -> ui-loading, Detail::Unavailable -> ui-details-unavailable); crates/app/src/reader.rs:39-57, :396; crates/desktop-gallery/src/bridges/gallery_state.rs:~262
- L967 [wrong-behavior] A reloaded window now gets its own pump. `start` returns early only for the same object (`self.started`). The library start runs on the worker, and the pump is subscribed in `library_started`. A reloaded window's `Library` is started from `onLibraryStartDue`, `app::Library::start` returns the running library, and the new object subscribes its own pump.
  - quote: `Today the pump is bound to a `Library` object, exists only     after `library().start()` succeeds (`desktop/src/library.rs:105-122`), runs from `startHooks` after the first list     (`Main.qml:752-757`), and is not made again for a window rebuilt by a live reload, since `start` returns early once     the library runs (`library.rs:101-103`).`
  - evidence: crates/desktop-library/src/library.rs:247-300; crates/desktop/qml/Main.qml:131-139 (onStarted -> startHooks; onLibraryStartDue -> library.start()), :1035-1040
- L978 [renamed-or-moved] `Change` moved to pg-model (crates/model/src/job.rs). `Library::changes` and the 256 cap are at other lines in crates/app/src/library.rs.
  - quote: `` `Change` is a fieldless enum   (`crates/jobs/src/events.rs:127-141`: `Progress`, `Scanned`, `Imported`, `Round`, `Writes`, `Turned`), handed out as   `Bus<Change>` by `Library::changes` (`crates/app/src/library.rs:160`). The bus holds 256 events per subscriber   (`library.rs:99`). ``
  - evidence: crates/model/src/job.rs:9-23; 8e96dbd4; crates/app/src/library.rs:175 (Bus::new(256)), :285 (changes)
- L982 [wrong-behavior] `pixels_changed(&self, file: FileId)` already takes the file id, and it records the file in `turned_files`, which `Writer::take_turned` reads for `wake_turned`. It has two call sites, `complete_write` and `keep_turn_in_catalog`. `Turned` is also published when a turn write is dropped. `copy_and_done` returns `Result<()>`. The `write_done` whose result is used is in `complete_write`, and it returns `Option<Generations>`. The desktop match is at desktop-library/src/library.rs:71.
  - quote: `Today `Turned` names no file     (`crates/writeback/src/lib.rs:207-209`), and the write-back publishes it once per file. Verified: the write-back's     `job` is in scope at all three call sites of `pixels_changed` (`crates/writeback/src/lib.rs:611`, `:679`, `:695`),     so `pixels_changed` takes `job.file_id`.`
  - evidence: crates/writeback/src/lib.rs:209-214 (turned_once), :503-506, :898-947, :1058-1067; crates/app/src/library.rs:322-326; crates/catalog/src/queue.rs:336
- L1023 [status-stale] Already built. The video's and the animation's paths are read on the point lane, and a reply that a newer play or start has superseded is dropped by ticket. MediaView.qml has moved to the desktop-gallery crate.
  - quote: `A path for a video or an animation that arrives after the   viewer has moved on (`MediaView.qml:57-64`) is dropped.`
  - evidence: crates/desktop-media/src/video_source.rs:33-61 (point().file_path, plays.is_latest(ticket)); crates/desktop-media/src/animation.rs:100-125; crates/desktop-gallery/qml/MediaView.qml
- L1049 [wrong-value] The grid and the viewer do have Accessible properties now. GridCell has a role and a description, GalleryGrid has one, and the viewer's Hud has a role and a description. RatingBar, TopBar and LaneRow do too. GridRow.qml moved to desktop-gallery. `deadline.rs` (line 1052) moved to desktop-shared.
  - quote: `The grid and the viewer have no `Accessible` properties at all today (only `LogPanel`,   `StatusBar` and `InboxPanel` do), and a row's roles (`GridRow.qml:16-28`) have none for "pending".`
  - evidence: crates/desktop-gallery/qml/GridCell.qml:420-421; crates/desktop-gallery/qml/GalleryGrid.qml:193; crates/desktop-gallery/qml/Hud.qml:230-231; crates/desktop-gallery/qml/GridRow.qml:13-51; crates/desktop-shared/src/deadline.rs
- L1072 [wrong-behavior] Pause is no longer a toggle: it is a per-lane command, `set_lane_paused(number, paused)`, plus `LibraryService::set_paused(bool)`. `HeightCell::set` is in shared.rs, not runner.rs. A rescan's scans are already queued off the GUI thread on the window-writes worker. The add's checks (the probe-thread row at line 1071) already run on their own thread.
  - quote: `| the control lane, one thread  | every request that changes the library job: the thumbnail height, pause, the saving of crops, a wake, a rescan's scans                      | in the order the GUI made them. On a pool, two heights or a pause and an unpause could be applied reversed: the height is last-writer-wins (`crates/library/src/runner.rs`, `HeightCell::set`) and pause is a toggle (`desktop/src/library.rs:245-249`) |`
  - evidence: crates/desktop-library/src/library.rs:540-548 ("a command, not a toggle"); crates/app/src/library.rs:369-381; crates/library/src/shared.rs:92-101; crates/desktop-library/src/library.rs:397-410, :494-538
- L1036 [other] The window now also writes verdicts and fix marks. Neither the R4 ack table (line 563, "a file command (rate, turn, border mark)") nor R6 or Part 4 lists them.
  - quote: `Ratings, turns, border marks, saved views, the session and the folders are already commands (Part 1).`
  - evidence: crates/app/src/edit.rs:42-49 (set_verdict, set_fix); crates/desktop-gallery/src/gallery/edits.rs:172-297; crates/catalog/src/borders.rs:85-95 (set_verdict)
- L668 [renamed-or-moved] The providers moved to the desktop-search crate.
  - quote: `The desktop's providers call them   (`crates/desktop/src/providers.rs:44-119`). The facade checks the calling thread's role on every blocking call, in   every build, and `write` checks it in `pg-catalog`. The image providers' Qt pool threads (`Job`,   `crates/desktop/cpp/providers.cpp:98-120`)`
  - evidence: git ls-files: crates/desktop-search/src/providers.rs, crates/desktop-search/cpp/providers.cpp:100-105 (class Job : QRunnable, run()); 1aa9ab10
- L928 [wrong-value] `grid_entry` now takes a `LinkId`, and a new `grid_entries` serves the file-id reads. `pending_import`, listed at line 932 as beginning its own deferred transaction, is now a `pub(crate)` oracle over one statement (`oracle_rows`) and begins no transaction. `details` is at details.rs:15-17.
  - quote: `One autocommit statement (`grid_entry`,     `crates/catalog/src/browse/read/grid.rs:100-106`) simply runs inside the snapshot.`
  - evidence: crates/catalog/src/browse/read/grid.rs:153-166; crates/catalog/src/work.rs:803-806; crates/catalog/src/browse/read/details.rs:15-17
- L1001 [renamed-or-moved] The pump files moved with the desktop split. The pump claims themselves still hold: library pump `recv()`, notices pump, Yandex pump calling `take()` and discarding it, and the log panel's unbounded channel.
  - quote: `the Yandex pump's events carry nothing (`desktop/src/yandex.rs:127-128`: its change is `()`,   since a poll reads the whole state)`
  - evidence: crates/desktop-search/src/yandex.rs:249-256; crates/desktop-library/src/library.rs:50-78, :283-291; crates/desktop-core/src/pump.rs:17-31, :125-131; crates/desktop-library/src/notices.rs:411-430; crates/desktop-library/src/log_model.rs:128-129; crates/jobs/src/events.rs:109-114
- L491 [renamed-or-moved] `desktop/src/library.rs` is now crates/desktop-library/src/library.rs (on_pass, :303-353). Main.qml's handlers have moved within the file: onScanned and onImported are at :180-181, onFilesChanged at :185, the toast at :625 and applyView at :373. The same QML drift affects lines 586, 589, 996-997, 1016 and 1045.
  - quote: `(through the listing     lane, as `Scanned` does today, `desktop/qml/Main.qml:127-128`, `:255-265`), the facets (`Main.qml:142-145`), the     details slots, the views, the roots, the status lines, and the inbox's poke (`desktop/src/library.rs:134-160`).`
  - evidence: crates/desktop/qml/Main.qml:145-146, :180-185, :373-374, :625; crates/desktop-library/src/library.rs:303-353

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
- L1049 [status-stale] This can be answered from the code. The scanner records only the extensions in one table, and neither xmp nor json is in it, so it never records a sidecar.
  - quote: `**Sidecars:** whether the scanner accepts `.xmp` and `.json` files. No sidecar code was found, but the scanner's extension list was not read   (§5.1).`
  - evidence: crates/model/src/media.rs:1-2 and :19-44: `EXTENSIONS` is "every extension the library holds" (jpg, jpeg, jfif, png, gif, webp, bmp, tif, tiff, mp4, m4v, mov, webm, mkv, avi, wmv, mpg, mpeg, 3gp), and "every list of extensions in the workspace is read from this table". The list was the same at 1d99ea4b (media.rs:254-255).
- L1059 [status-stale] This can be answered: a HEIC file is never listed, so it neither reaches the import nor fails there. heic and heif are not in the scanner's extension table.
  - quote: `**Import and HEIC:** no HEIC decoder exists (checked). Whether a HEIC file is skipped or fails on import is not checked.`
  - evidence: crates/model/src/media.rs:24-44 has no heic or heif entry. A search of crates/ for heic finds only a client facet test (crates/client/src/facets.rs:93) and a Yandex content-type test (crates/yandex/src/fetch.rs:513).
- L1019 [stale-commit-or-date] Migrations exist now. The catalog is at schema version 4, and migrations are SQL files listed in `MIGRATIONS`, not `TO_N` constants. No `TO_2` exists in the code.
  - quote: `From `TO_2` on, it is a migration step (`PLAN.md` §8 M2).`
  - evidence: crates/catalog/src/schema.rs:95-101 lists `migrations/v2_placeholder_marks.sql`, `v3_deferred_ddl.sql` and `v4_link_triggers_unsorted.sql` (added in 2d4cdcc0 and 34674adb/1f962907, 2026-12-08/09). `git grep TO_2 -- crates` finds nothing. PLAN.md:352-355 (Status 2026-12-08) describes the frozen baseline and the migrations.
- L1033 [status-stale] Culling flags are built. The verdict (none, reject, maybe, pick) and fix-mark work replaced §3.5 on 2026-12-05, with rejects hidden by default. The order of work still lists them as work to do.
  - quote: `culling flags (§3.5)`
  - evidence: crates/catalog/src/baseline.sql:101-110 (`verdicts`, `fixes` tables); f1474f86 "Verdict plan step 2: keep verdicts and fix marks in the catalog"; 26450fa8 "Verdicts in the rating bar"; `Query.hide_rejected` in crates/catalog/src/browse/read/grid.rs:212. docs/plans/VERDICT_FIX_PLAN.md:30 says it "Supersedes the none/pick/reject proposal in docs/plans/LIBRARY_FEATURES_PLAN.md §3.5".
- L712 [wrong-behavior] The rebuild no longer uses pg-dbfile's replace. Since 2026-12-01 it is a resumable state machine with a manifest: it moves the old file's parts to the `.replaced` name with `pg_platform::file::move_parts`, then swaps the building file in. `pg_dbfile::replace_database` is now called only by its own test.
  - quote: `The current catalog is kept as `catalog.sqlite.replaced`, the way a   rebuild keeps it, through `pg-dbfile`'s replace.`
  - evidence: At 1d99ea4b, crates/catalog/src/rebuild.rs:120 called `pg_dbfile::replace_database(path, &replacement, ".replaced")`. 8689275a (2026-12-01) removed the call. Now rebuild.rs:1-30 (phases Start..Swap, manifest `<catalog>.rebuild`) and :1347-1356 (`move_aside` -> `move_parts`). `git grep replace_database -- crates` matches only crates/dbfile.
- L706 [other] The list of kept copies is incomplete. Before it migrates a catalog of an earlier version, the app also copies it aside as `catalog.sqlite.pre-v<N>.bak`. With migrations v2 to v4 now present, that copy is made. The sentence also lists only ratings and border marks as catalog-only data. Verdicts and fix marks (since 2026-12-05) are catalog-only too and are never written to a file.
  - quote: `The copies the app keeps today (`catalog.sqlite.replaced`, from a rebuild) are not backups, because they exist only after a rebuild.`
  - evidence: crates/catalog/src/rebuild.rs:110-118 (`backup_path`: `.pre-v{version}.bak`, "Copy the catalog ... aside before it is migrated forward"); crates/catalog/src/inbox.rs:45-47; crates/README.md:345 names `.pre-v*.bak` and `.replaced*`. VERDICT_FIX_PLAN.md:21-22 says verdicts and fix marks are "Catalog only"; the tables are baseline.sql:101-110.
- L723 [other] The kept files also include the pre-migration copies, `catalog.sqlite.pre-v<N>.bak`, which the app never deletes either. A health panel that lists only `.replaced` files would miss them.
  - quote: `the app keeps `catalog.sqlite.replaced` files and never deletes them (`PLAN.md` §8 M2).`
  - evidence: crates/catalog/src/rebuild.rs:110-118 (`backup_path`, "A copy already there ... is kept"); crates/README.md:345 tells the user to delete `.pre-v*.bak` and `.replaced*` by hand.
- L612 [renamed-or-moved] The file moved when the desktop app was split into area crates.
  - quote: `It needs a C++ bridge like `crates/desktop/cpp/clipboard.cpp``
  - evidence: 1aa9ab10 (2026-12-05, "Split the desktop app into area crates"): R100 crates/desktop/cpp/clipboard.cpp -> crates/desktop-shared/cpp/clipboard.cpp. `git ls-files crates/desktop/cpp/clipboard.cpp` is empty.
- L931 [renamed-or-moved] The file moved to crates/desktop-shared. The behaviour still holds: only the inbox's notices code in crates/desktop-library/src/notices.rs:768,799 calls `copy_text`.
  - quote: `Copying reuses the clipboard bridge (`crates/desktop/cpp/clipboard.cpp`), which today copies only the inbox's text.`
  - evidence: 1aa9ab10: crates/desktop/cpp/clipboard.cpp -> crates/desktop-shared/cpp/clipboard.cpp; crates/desktop-shared/src/bridges/clipboard.rs:1.
- L891 [renamed-or-moved] keymap.rs moved to crates/desktop-shared/src/keymap.rs on 2026-12-05. Also, that file is only the Qt glue: its own header says the key map and the hint lines belong to pg-client (`crates/client/src/keys.rs`).
  - quote: `The keys are already in `crates/desktop/src/keymap.rs` and `GlobalShortcuts.qml`.`
  - evidence: 1aa9ab10: R077 crates/desktop/src/keymap.rs -> crates/desktop-shared/src/keymap.rs. crates/desktop-shared/src/keymap.rs:1-7: "The key map's Qt glue (`pg_client::keys`) ... The map and the hint lines are pg-client's." GlobalShortcuts.qml is crates/desktop-shared/qml/GlobalShortcuts.qml.
- L1056 [renamed-or-moved] The desktop app is now split across crates/desktop and crates/desktop-core, -gallery, -library, -media, -search and -shared, so a check limited to `crates/desktop` no longer covers the UI. Re-checked across all of them: still no info panel and no Explorer call.
  - quote: `**Absence checks:** no info panel and no Explorer action exist in `crates/desktop` (checked in the QML and the Rust code; confirm in the running app).`
  - evidence: 1aa9ab10 split the app. `git ls-files 'crates/*.qml'` shows the QML under crates/desktop-gallery, desktop-library, desktop-search and desktop-shared. A search of crates/ for explorer.exe, SHOpenFolderAndSelectItems or ShellExecute finds nothing, and no InfoPanel QML exists.
- L577 [contradiction] MOUNT_POINTS_PLAN.md does not treat sync folders as incoming library roots. It says cloud-sync folders stay refused as roots, and that a cloud-sync placeholder inside a root is not followed.
  - quote: ``MOUNT_POINTS_PLAN.md` mentions sync folders as library roots that come in. This is the outward direction.`
  - evidence: docs/plans/MOUNT_POINTS_PLAN.md:31 (decision 8): "Cloud-sync folders (reparse folders that resolve to themselves, such as the user's `Dropbox` ...) stay refused, with a sentence that names them." Also :33 and :148.
- L662 [wrong-behavior] `Thumbs.db` and other non-media files cannot enter the library. The scanner records only the extensions in `pg_model::media::EXTENSIONS`. It also already skips a fixed set of folders by name, such as `$RECYCLE.BIN`, `System Volume Information`, `_quarantine`, `.thumbnails` and `@eaDir`. Only files with a media extension, such as generated JPEG previews, can end up in the library unwanted.
  - quote: `Cloud temp files, `Thumbs.db` and generated previews end up in the library.`
  - evidence: crates/model/src/media.rs:1-2, :19-44 (the scanner records only these extensions; no db or tmp). crates/scan/src/skip.rs:1-50 (SKIP_ANY, SKIP_WINDOWS, SKIP_POSIX folder-name rules).
- L803 [contradiction] Removing a library folder never sends files to the Recycle Bin. It deletes only the catalog rows, so "a removed folder" cannot be the reason for an entry in a list of files the app sent to the Recycle Bin.
  - quote: `the reason (a duplicate removal, a move, a removed   folder)`
  - evidence: crates/catalog/src/removal.rs:1-20: "its files go from the catalog, with their analyses, ratings and queued writes". The steps mark files missing, delete rows and shrink the file, and nothing touches the files on disk. No Recycle Bin code exists in crates/ (no IFileOperation or SHFileOperation).
- L751 [wrong-behavior] Two things are wrong. First, journal.rs is the inbox's own write journal. Its only disk-full mention is about its own file failing to write, not about the inbox reporting other jobs' disk-full errors. Second, some checks before work starts do exist. pg-spill (added 2026-12-01) reserves disk space for a pass's scratch work and refuses a claim the disk cannot hold before any work starts, with headroom kept by priority. The catalog checks free room before a migration or a VACUUM.
  - quote: `The inbox reports disk-full errors after they happen (`crates/app/src/inbox/journal.rs`), and I found no warning before a job starts.`
  - evidence: crates/app/src/inbox/journal.rs:11-12. crates/spill/src/error.rs:9-24: `OutOfSpace` is "refused before any work starts" (crate added in 8689275a, 2026-12-01). It is surfaced as `ScanError::OutOfSpace` (crates/scan/src/error.rs:110) and handled in crates/library/src/passes.rs:267,365. crates/catalog/src/lifecycle.rs:333-409: `ensure_room_to_migrate`, `VACUUM_ROOM` and `has_room`. A full disk mid-write is detected by `pg_platform::file::is_out_of_space` (crates/platform/src/file.rs:681).
- L899 [other] Accessible properties are set in more files than InboxPanel.qml: LaneRow, LogPanel, StatusBar, RatingBar, TopBar, GridCell, Hud and GalleryGrid. Some were added after the record commit. Also, other plans do specify per-control accessibility, though no plan covers accessibility as a whole: VERDICT_FIX_PLAN.md:262 (RatingBar) and VOLUME_OFFLINE_PLAN.md:889,896 (GridCell, Hud).
  - quote: `Accessible names exist on a few controls only (`InboxPanel.qml`). Accessibility is in no plan,`
  - evidence: `git grep 'Accessible\.' -- 'crates/*.qml'` matches crates/desktop-shared/qml/{InboxPanel,LaneRow,RatingBar,StatusBar,TopBar}.qml, crates/desktop-library/qml/LogPanel.qml and crates/desktop-gallery/qml/{GridCell,Hud,GalleryGrid}.qml. At 1d99ea4b the matches were InboxPanel, LaneRow, LogPanel and StatusBar.
- L783 [broken-link] §8.1 describes exporting files (copies, sizes, JPEG, HTML) and says nothing about CSV, so the reference supports nothing.
  - quote: `Read-only. The result can be exported as CSV (§8.1).`
  - evidence: docs/plans/LIBRARY_FEATURES_PLAN.md:508-531 (§8.1) contains no CSV. The only CSV mention in the doc is line 783.
- L852 [other] Verdicts (pick, reject, maybe) and fix marks are now catalog edits that can be changed by mistake, one keypress each. The list leaves them out.
  - quote: `Ratings, border marks, albums and tags can be changed by mistake.`
  - evidence: crates/catalog/src/baseline.sql:101-110 (`verdicts`, `fixes`); f1474f86 and 26450fa8 (2026-12-05).
- L844 [status-stale] This is in the present tense, but no duplicate compare exists. PLAN.md says the duplicate review's group, compare and keep views are not built.
  - quote: `The duplicate compare handles pairs; this handles a set.`
  - evidence: docs/plans/PLAN.md:266: "Duplicate review (not built: the desktop has a Duplicates facet, but no group, compare or keep view yet; M3)"; PLAN.md:379.

**Owner decisions:**

- {"line":1047,"question":"Should §4.1 text search turn FTS5 back on (through `LIBSQLITE3_FLAGS` or a change to the fork), or use another index, given that the fork leaves FTS5 out on purpose for a security reason?","context":"The pinned fork's `photo-gallery-defaults` build omits FTS5 because \"a crafted catalog file reaches the FTS5 code even with `trusted_schema` off\" (fork libsqlite3-sys/build.rs:344-346, rev 6f5c6dab). That is a deliberate security choice. §16 and §4.1 treat FTS5 as an open fact to check, but it is now a design choice the owner has to make."}
- {"line":749,"question":"Should the §10.4 free-space guard build on pg-spill's reservation model (claims with headroom by priority, refused before work starts), or be a separate estimate per job?","context":"crates/spill (added 2026-12-01) already reserves scratch-disk space per owner and refuses a claim before work starts (crates/spill/src/error.rs:9-24, claim.rs). That covers part of what §10.4 proposes. §10.4's pause-and-resume and its 5%/5 GB margin differ from pg-spill's refusal and its per-priority headroom."}
- {"line":1033,"question":"Should §3.5 (culling flags) be marked built and superseded by VERDICT_FIX_PLAN.md, and should its open decisions (keys, XMP:Rating -1, hidden by default) be removed?","context":"VERDICT_FIX_PLAN.md:30 says it supersedes §3.5. Verdicts are built (f1474f86, 26450fa8; rejects hidden by default via `Query.hide_rejected`). The doc's header (line 5, outside this range) still says \"Nothing here is in the code yet\"."}

## IMPORT_TRACING_PLAN.md 1-679

agent afdc8dc2307a8fb5e

**Summary:** The Status table's paths and test names are mostly current: every named test exists, and the Built states hold. The exceptions are C1's moved thread-hooks file, C14's wrong evidence files, and the Linux-check and validation notes, which predate 07cdf443 and 856bea70. The §7 contract is stale where F19-F21 and the Linux sampler changed it (Unit::Listing, unit_paused/paused_ms, link_units writing a pair, no Linux attach), and Q4 contradicts the built folder unit. The record header understates how much of the doc postdates a0b17b53.

- L3 [stale-commit-or-date] The header pins the whole doc to a0b17b53, but much of it was written later: the Status table and its notes (2026-12-08 validation, F18-F22 'Built 2026-12-09'), §1's 2026-12-08 measurements and planner-stability fix, and the C13 runs. Only the audit (§1's first reading, §2-§4 file:line references) reads a0b17b53.
  - quote: `> Record: content as of commit `a0b17b53`, 2026-12-07.`
  - evidence: git log on the doc: 9950e96b (12-07), 00e13c0d, b49d37ba, 2825e288, b5e3bf33, 07cdf443, 2d4cdcc0 (12-08), 856bea70 (12-10, adds F18-F22). I spot-checked about 30 audit references against a0b17b53 (e.g. walk.rs:82/1139/1294/1446, coordinator.rs:51/1233/1266, lifecycle.rs:567, catalogs.rs:75, Cargo.toml:37 dev-dependency) and they match that commit, not HEAD.
- L9 [wrong-value] The run was not a full import, and E: does not hold 14M files. §1 says the user stopped the run after about 53 minutes, still in the scan, at 14.0M files. Later plans give E: about 97.6M files.
  - quote: `It was prompted by a full import of a 14M-file volume (E:)`
  - evidence: This doc lines 107-110 ('stopped by the user after about 53 minutes, still in the scan'); docs/plans/NTFS_MFT_SCAN_PLAN.md:138 ('E: has 587,166 folders and 97.6M files'); FAST_FIRST_IMPORT_PLAN.md:435 ('of E:'s ~97.6M').
- L24 [contradiction] F18-F22 were added on 2026-12-09/10, in commit 856bea70, after that validation. So 'every task' was not validated together on 2026-12-08, and the counts that follow (139 test binaries, the whole of `just lint`) do not cover them.
  - quote: `Every task was written at once and validated together (2026-12-08).`
  - evidence: git show 856bea70 -- docs/plans/IMPORT_TRACING_PLAN.md adds rows F18-F22 ('Built 2026-12-09'); the commit date is 2026-12-10.
- L26 [status-stale] Part of the Linux check did run after this was written. Commit 07cdf443 reports that its cargo-deny and module-cycle steps were run and their faults fixed. Only the Linux tests (e.g. `a_linux_sample_climbs_a_whole_chain_of_calls`) are still owed, as far as git history shows.
  - quote: `The Linux check has not run: it is every row's remaining Next`
  - evidence: 07cdf443 'Log: services run in resident spans; the Linux check's deny and cycles pass' (body: 'cargo-deny (the Linux check): ...', 'Module cycles ...'). No later commit reports the Linux tests.
- L77 [renamed-or-moved] The mounts' thread hooks no longer live in `platform/src/mounts.rs`. Commit 07cdf443 moved them, with `millis`, to the leaf module `mounts::threads`.
  - quote: ``platform/src/mounts.rs` thread hooks`
  - evidence: crates/platform/src/mounts/threads.rs:23 `pub fn set_thread_hooks`, :28 `thread_started`, :36 `idle_for`, :41 `millis`. 07cdf443 message: 'the mounts' thread hooks and millis to mounts::threads'.
- L90 [wrong-value] The evidence points at the wrong files. Neither tuning.rs nor passes.rs emits a config event, and neither did at 00e13c0d. `library.config` is in runner.rs, and each `<pass>.config` is emitted by its own pass crate.
  - quote: `` | C14 | A `<pass>.config` event per pass and a `library.config` event per job start | Built | `library/src/tuning.rs`, `passes.rs` | — | ``
  - evidence: crates/library/src/runner.rs:428 "library.config"; crates/import/src/lib.rs:301 "import.config"; crates/import/src/hashes.rs:128 "hashes.config"; crates/import/src/pairs.rs:210 "pairing.config"; crates/borders/src/lib.rs:346 "borders.config"; crates/thumbs/src/lib.rs:510 "thumbs.config"; crates/thumbs/src/placeholders.rs:277 "placeholders.config"; crates/scan/src/walk.rs:2139 "scan.config". `git grep config` on library/src/tuning.rs and passes.rs finds no event.
- L120 [wrong-behavior] These 2026-12-08 relist figures are stated in the present tense, but the relist path has changed a lot since. In 856bea70, R2 stops a walk that began on an empty catalog from running the relist's probe, and R3 changes how batches are written. The first-scan figure and the next sentence ('each probe takes and releases ... one read transaction per file') no longer describe a first scan.
  - quote: `the rescan's relist takes 4.2 s and the first scan's 2.7 s (from 18.2 s).`
  - evidence: crates/catalog/src/seen.rs:54-66 (`probe`: `if self.began_empty.get() { return Ok(Probe::Changed { prior: None }); }`, FAST_FIRST_IMPORT_PLAN R2); 856bea70 message ('R2: a walk that began on an empty catalog skips the relist's probe').
- L213 [wrong-value] The trace record that was built is 32 bytes, not about 12. At 32 B the raw estimate is about 2.2 GB, not 840 MB.
  - quote: `About 12 B per event, 14M files × 5 events ≈ 840 MB raw (inferred).`
  - evidence: crates/span/src/trace.rs:14 ('[`TRACE_RECORD_BYTES`] = 32 bytes, four little-endian `u64` words'), :39 `pub const TRACE_RECORD_BYTES: usize = 32;`. FIRST_IMPORT_FOLLOWUPS_PLAN.md O6 also calls §2.3's 12 B stale.
- L544 [wrong-value] This figure comes from §2.3's 12-byte record. The built record is 32 bytes, so the raw estimate is about 2.2 GB.
  - quote: `(the ~840 MB raw estimate should compress several-fold, inferred)`
  - evidence: crates/span/src/trace.rs:39 `TRACE_RECORD_BYTES: usize = 32`.
- L545 [wrong-behavior] The Linux sampler that was built walks frame pointers only; there is no unwind-table walk. It also cannot sample another process (the driver's `sample` is Windows x64 only).
  - quote: `Linux: a per-thread signal with a frame-pointer or unwind-table walk`
  - evidence: crates/platform/src/sampler.rs:23-35 ('Linux, this process: a real-time signal ... walks the frame-pointer chain'; 'Linux, another process: not built (Unsupported)'); crates/driver/src/main.rs:141 ('Windows x64 only').
- L546 [broken-link] BOUNDED_MEMORY_PLAN.md does not mention this plan or D-7. Its rows for the same functions also disagree with D-7's 'Built': 3.4.7 (`removal_files_of`) and 3.4.8 (delete `adopt_hidden_folders`) are both 'Not built', while D-7 here says both were made bounded.
  - quote: `D-7 is also cross-referenced from `BOUNDED_MEMORY_PLAN.md`, which owns the bounded-memory rule.`
  - evidence: `git grep -n -i 'IMPORT_TRACING\|D-7' docs/plans/BOUNDED_MEMORY_PLAN.md` finds nothing; BOUNDED_MEMORY_PLAN.md:217-218 'Not built'; crates/catalog/src/removal.rs:352-355 (`removal_files_of`: 'no list of their folder ids is read into memory (D-7)'); crates/library/src/removals.rs:40 `SWEEP_CHUNK`.
- L547 [contradiction] As built, the walk's folder unit is `Unit::Folder(ordinal)`: a per-walk counter that restarts at 0 each walk, not the catalog folder id. F19 in this doc says 'linked to `Folder(ordinal)`', which contradicts Q4.
  - quote: `Folders get their folder id.`
  - evidence: crates/scan/src/walk.rs:2206 `let mut ordinal: u64 = 0;`, :2226 `tallies.folder.unit(Unit::Folder(ordinal), &label)`, :2234 `link_units(listing, Unit::Folder(ordinal))`; already so at 00e13c0d (walk.rs:2089). FIRST_IMPORT_FOLLOWUPS_PLAN.md O15 records the same mismatch.
- L606 [missing-symbol] The contract has not caught up with F21. The slow-unit event now also carries `paused_ms` and leaves pauses out of `ms`, and `pg_span::unit_paused(dur)` is a new public function that the contract does not list. §7 says a signature change is made here first.
  - quote: `fields `unit_kind`, // `unit`, `unit2`, `label`, `ms`, `cpu_ms`, `steps` (text `name=ms,…`)`
  - evidence: crates/span/src/unit_scope.rs:24 `pub fn unit_paused(dur: Duration)`, :102-128 (the event's `paused_ms`; 'its time is without its pauses').
- L607 [missing-symbol] F19 added the variant `Listing(u64)`, which the contract does not show.
  - quote: `pub enum Unit { File(u64), Identity { volume: u64, file_ref: u64 }, Folder(u64), Batch(u64), Other(u64) }`
  - evidence: crates/span/src/unit.rs:26-30 `Listing(u64)`; kind name 'listing' (:42).
- L609 [wrong-behavior] `link_units` writes two trace records (LinkFrom and LinkTo), not one. The scan also uses it to link a worker's `Listing` to the walk's `Folder(ordinal)`, not only an identity to a file id.
  - quote: `pub fn link_units(from: Unit, to: Unit);               // one trace record: the scan's identity becomes a catalog file id`
  - evidence: crates/span/src/unit_scope.rs:28-35 ('one pair of trace records'; `emit(TraceOp::LinkFrom, ...)`, `emit(TraceOp::LinkTo, ...)`); crates/scan/src/walk.rs:2234.
- L655 [wrong-behavior] `Sampler::attach` is not built on Linux; it returns Unsupported. F15's Next already says so, but the contract still promises ptrace.
  - quote: `another process (`pg-driver sample`; Windows through dbghelp's StackWalkEx, Linux through ptrace, where permitted).`
  - evidence: crates/platform/src/sampler.rs:33-34 ('Linux, another process: not built ([`std::io::ErrorKind::Unsupported`])'), :118-122; crates/platform/src/sampler/linux.rs:82.
- L659 [wrong-behavior] `Frame::module` indexes the sampler's own module table (`Sampler::modules()`, in the order first seen), not the free function `modules()` (the loader's list now). The contract also leaves out `Sampler::modules` and `Frame::NO_MODULE`.
  - quote: `pub struct Frame { pub module: u32, pub offset: u64 }   // module index into modules()`
  - evidence: crates/platform/src/sampler/stack.rs:20-31 ('The index of the frame's module in the sampler's module table ([`Sampler::modules`])', `NO_MODULE = u32::MAX`); crates/platform/src/sampler.rs:140 `pub fn modules(&self) -> &[Module]`, :147 free `modules()`.
- L676 [wrong-behavior] `assert_coverage` now judges only the calling test's own spans, through `own_records` (the span trees begun on the calling thread), because a capture holds every thread's records. The Status notes (lines 47-48) say so, but §7.3 does not, and it leaves out `own_records`.
  - quote: `asserts that, for every closed span of that name, the exclusive steps cover at least `min` of   its active (not idle, paused or parked) thread time`
  - evidence: crates/testkit/src/capture.rs:254 `pub fn own_records`, :272-279 (`assert_coverage` calls `coverage(&own_records(records), span)`).
- L678 [other] The reader list is out of date. The driver now also has `log trace --summary [--top N]` and `log trace --course <SECONDS>` (F19, 41071774, 96717839), `log windows` (96717839), `log tail`, and `log steps --older-ms` / `log units --top`.
  - quote: `` `pg-driver log steps <file>`, `pg-driver log units <file>`, `pg-driver log trace <file> [--unit …]`, ``
  - evidence: crates/driver/src/main.rs:159-243 (`LogCommand::{Open, Summary, Tail, Steps{older_ms}, Units{top}, Windows{span,tally,gauge}, Trace{unit, summary, top, course}}`).
- L97 [other] The audit's D-5 (§4 line 529) also said `Role::Removal` and `Role::Names` were unused. As built, `Role::Removal` is now used (hide, delete, startup sweep and park), but `Role::Names` is still unused. It is now reserved for the future names.sqlite feeder, and mount records go through `Pool`, not `Role::Names` as §3.1 line 291 proposed. The Built row does not say this.
  - quote: `| D-5 | Connection roles are wrong (pool opens as `keeper`; hide, del, crop and the cut checker as `coordinator`) | Built | `Role::Pool`, `Role::Crop`; `app/src/catalogs.rs`; writeback opens as `Pool` |`
  - evidence: crates/library/src/coordinator.rs:2035, 2080, 2131, 2231 (`Role::Removal`); crates/catalog/src/role.rs:42-44 (`Names`: 'not built yet. Not the volume names the mount records write: those go through the app's pool'); no `Role::Names` use outside role.rs.

**Owner decisions:**

- {"line":66,"question":"Is F13 (correlation id) still 'Built', given that a file cannot yet be followed from its listing to its thumbnail as Q4 intended? Or should it be reopened, or point to FIRST_IMPORT_FOLLOWUPS_PLAN O6/O12/O15?","context":"The scan tags its per-file records (`scan.file`, walk.rs:1685) with the folder's unit, not an Identity unit. Identity appears only in the link pair written by flush_staged (writers.rs:243-248, 313-318), so `--unit file:N` finds only the link pair. F13's evidence is a reader test on synthetic records. FIRST_IMPORT_FOLLOWUPS_PLAN O12 says so and proposes the fix (O6, O15)."}
- {"line":231,"question":"Should §2-§4 (written in the present tense: 'never logged', 'untimed', 'Lost today') get a note that every gap and defect they list was closed by a Built row, or stay as an unmarked record pinned to a0b17b53?","context":"Every F, C and D row is Built, and the code now has most of the proposed names (scan.relist, scan.teardown, cursor.build, catalog.tx.gate/busy, mark_missing.read/write, drive.probe, coord.route, ui.lag_ms, scan.config). The file:line references are correct at a0b17b53 but have drifted at HEAD (e.g. walk.rs relist 1139→1913, INLINE_ENTRIES 82→118; `AHEAD` is now `AHEAD_ENTRIES`, pool.rs:66)."}
- {"line":51,"question":"Should this plan's Status point to FIRST_IMPORT_FOLLOWUPS_PLAN's observability rows (O1, O2, O5, O6, O12, O15, O25, G1) as the open follow-ups that amend F2, F4, F7, F10, F12, F13, F17, F19, Q1, Q4 and §7.1?","context":"afd26f42 (2026-12-10) added FIRST_IMPORT_FOLLOWUPS_PLAN.md, whose O-rows say they change this plan's items and contract ('IMPORT_TRACING_PLAN.md F12, §7.1 and LOGGING.md first'; O6 says '§7.1's Unit list and link_units are stale'). This plan does not mention them, and every row's Next here is '—' or the Linux check."}
- {"line":26,"question":"Does the partial Linux check of 07cdf443 (deny and module cycles) count, and which rows still owe the Linux test run?","context":"F10 and F15 name the Linux check explicitly. Line 26 says it is every row's remaining Next. The commit history shows deny and cycles fixed and passing, but no Linux test run."}

## IMPORT_FAILURES_PLAN.md 1-635

agent a0e4761e4ff4b49e3

**Summary:** Heavily stale. Item 5 itself (io_attempts, the retry policy, the cap, the observer) is still unbuilt, so its open status holds. But much of what the plan builds on has changed, some of it before the 3ee33730 record date. AUDIT and BM 4.6 have landed, and the AUDIT plan has been rewritten. Already in the code: the typed read class (ReadFailed / Class::Read), video's Unopened replaced, Import leaving unreadable files pending with unreadable/complete counts, and cursor worklists. The thumbcache pending_sql/pending_in is deleted, and so are Budget, PG_PERF_LOG, the CLI, retry_errors and serial_drives. The schema is at v4 (migration files v2-v4). Nearly every line cite has drifted.

- L3 [stale-commit-or-date] The header vouches for content that was already partly stale at 3ee33730 (that commit deleted video/src/unopened.rs and made Import leave unreadable files pending). Much more changed after it: Budget removed, PG_PERF_LOG removed, the AUDIT plan rewritten, BM 4.6 built, schema migrations v2-v4, serial_drives gone. The only pointer line covers PLACE_TTL alone.
  - quote: `> Record: content as of commit `3ee33730`, 2026-11-28.`
  - evidence: git show 3ee33730 --stat (crates/video/src/unopened.rs | 19 -); git show 3ee33730:crates/import/src/lib.rs:242 `Err(e) if e.is_read() => { counts.unreadable += 1`; 094bc085 (PG_PERF_LOG gone), 14856c5f (Budget gone), b33cf639 (AUDIT 2-10 built), 2d4cdcc0 (a new table is a migration).
- L44 [wrong-value] `Budget` and its `budget` option were removed. Only the governor and `cpu_permit` remain.
  - quote: ``pipeline.rs`/`control.rs` gained `Budget`/governor/`cpu_permit``
  - evidence: git log -S"struct Budget" -> 14856c5f 2026-11-25 "Remove every memory cap"; crates/jobs/src/pipeline.rs:151-167 Options has no budget; crates/jobs/src/control.rs:305 cpu_permit.
- L48 [status-stale] AUDIT sections 2-10 were built on 2026-11-25. BACKGROUND_JOB_AUDIT_FIXES.md has since been rewritten: it no longer has sections D/B.2/B.7/C.5/E.2/F.1, and it says read-error retry and the attempt counter are owned by this plan. BM 4.6 (D35's paged thumbnail rounds) is Built. Only DECODE_ONCE 3.3 still carries the io_attempts design and the `TO_10` number.
  - quote: `**Three recorded, unimplemented plans already decide most of item 5**`
  - evidence: b33cf639 "Background job audit fixes"; docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md:11-14 "Owned by other plans, not repeated here: read-error retry, the attempt counter and the failure ledger (`IMPORT_FAILURES_PLAN.md` item 5)"; headings are 1,2,5,6,7,8,10 only; BOUNDED_MEMORY_PLAN.md:263-266 rows 4.6.1-4.6.3 Built; DECODE_ONCE_PLAN.md:407 "### 3.3 Migration TO_10".
- L53 [wrong-value] The catalog is at schema version 4. It has three migrations, which are SQL files, not `TO_N` constants, so the next one is v5.
  - quote: `the current build's schema is version 1 with no migrations, so the next one is `TO_2``
  - evidence: crates/model/src/versions.rs:62 `CATALOG_SCHEMA_VERSION: i64 = 4`; crates/catalog/src/schema.rs:95-101 MIGRATIONS = v2_placeholder_marks.sql, v3_deferred_ddl.sql, v4_link_triggers_unsorted.sql; schema.rs:45 BASELINE_SCHEMA = 1.
- L383 [wrong-value] The migration mechanism and its locations have changed. Migrations are `Step::Sql(include_str!("migrations/vN_*.sql"))` entries in `MIGRATIONS` (schema.rs:95). The baseline is `crates/catalog/src/baseline.sql`, not `schema.rs:705`. The next number is v5.
  - quote: `one migration at the next free number: **`TO_18`** at revision 9`
  - evidence: crates/catalog/src/schema.rs:93-101; crates/catalog/src/baseline.sql; git ls-files crates/catalog/src/migrations.
- L400 [wrong-behavior] `files` has no `rotation` column; the column is `turns`, and there is also `content_gen`. As written, the trigger would fail to create. The ledger's own stale trigger watches `mtime, size, turns, content_gen`. The same applies to the guard at line 413 (`f.mtime/size/rotation`) and the reset-trigger columns at line 163.
  - quote: `CREATE TRIGGER io_attempts_stale AFTER UPDATE OF mtime, size, rotation, missing ON files`
  - evidence: crates/catalog/src/baseline.sql:356-381 (files: ... turns, ... content_gen); baseline.sql:831 `CREATE TRIGGER file_failures_stale AFTER UPDATE OF mtime, size, turns, content_gen ON files`; writers.rs:1572-1574 record_failures_on guard `f.mtime ... f.size ... f.turns ... f.missing = 0`.
- L76 [status-stale] BM 4.6 has been built: a keyset walk per volume and an id-order merge with ExtSort in `pg_thumbs::pending::work`, plus `checkpoints.walk` and `thumb_failures_among`. `pending_in`/`pending_sql` were deleted. `fold`/`first_failed` still exist, but the due branch D-A describes no longer has a query to attach to.
  - quote: `D35 (`BOUNDED_MEMORY_PLAN.md` D35, 4.4-4.6) was the unimplemented per-height cache   state`
  - evidence: BOUNDED_MEMORY_PLAN.md:263-266 (4.6.1-4.6.3 Built); crates/thumbs/src/pending.rs:1-17; crates/thumbcache/src/reader.rs (no pending_sql/pending_in; git log -S"fn pending_sql" last touch 3ee33730); thumbs/src/lib.rs:302 fold, 842 `cache.checked(&snapshot, first_failed)`.
- L84 [missing-symbol] `PG_PERF_LOG` no longer exists. It was replaced by the single tracing pipeline (the run log and `PG_LOG`), whose spans and traces pg-driver reads. The same name appears at lines 180 and 627-628.
  - quote: `instrumented binary). **Build 1** = everything not gated by a measurement, plus the instrumentation (`PG_PERF_LOG``
  - evidence: git log -S"PG_PERF_LOG" -- crates -> 094bc085 2026-11-30 "Logging pipeline: one tracing pipeline for logs, spans and perf"; git grep PG_PERF_LOG -- crates: no hits; crates/log/src/lib.rs:6 `PG_LOG`.
- L112 [renamed-or-moved] The type is now `ImportStatus::Failed`, built by `status_sql` at query/src/lib.rs:136-141.
  - quote: ``Status::Failed` is `analysis.error IS NOT NULL`, `query/src/lib.rs:123-125``
  - evidence: crates/query/src/lib.rs:136 `fn status_sql(status: ImportStatus)`, :141 `ImportStatus::Failed =>`.
- L104 [renamed-or-moved] `Running` is a private struct in pg_jobs::control with no `failed` field. The count is `Progress.failed`, which `Control::add` increments. Lines 68 and 127 also say `Running.failed`.
  - quote: `(a) the status bar's "N failed" (`Running.failed`)`
  - evidence: crates/jobs/src/control.rs:34-45 (Running { progress, started, ... }); control.rs:657-663 `p.failed += u64::from(failed)`.
- L124 [wrong-behavior] Both passes now route their errors through `cache_failure`. Only a cache store error posts `CacheNotStored` and a cache read error `CacheNotRead`; every other error is the round's (`RoundFailed`). The "leading suspect" `pending_in` no longer exists: the thumbs work is `pg_thumbs::pending::work`.
  - quote: `**HEAD differs from the log:** `Thumbs::run` now catches a pass error and posts `CacheNotStored` (`aeb7d2cb`, `b4515c7b`; its text is misleading for non-cache errors); Placeholders still yields `RoundFailed`.`
  - evidence: crates/library/src/passes.rs:581-600 (`cache_failure`: CacheStore -> CacheNotStored, CacheRead -> CacheNotRead, other -> Err(Class::Other)); passes.rs:645 Placeholders `Err(stopped) => cache_failure(cx, stopped.error)`; thumbcache/src/reader.rs has no pending_in.
- L128 [status-stale] Since 3ee33730 (the record commit itself), a `Class::Read` failure leaves the file pending and only counts it as unreadable. A file changed while read is counted as `changed`. Only data and other failures reach `store_failure`. Also, `import --retry`/`--again` no longer exist: crates/cli was removed, and `retry_errors` was removed in 11ee8f67.
  - quote: `**Confirmed by code:** any `Err` from the import pipeline goes to `writer.store_failure``
  - evidence: crates/import/src/lib.rs:469-479 (`Err(e) if e.is_changed() => done.changed += 1`, `Err(e) if e.is_read() => done.unreadable += 1`, else store_failure); git show 3ee33730:crates/import/src/lib.rs:242; dce78ba0 "Headless driver replaces the CLI"; 11ee8f67 "retry_errors and its UNION branch go".
- L131 [renamed-or-moved] The trigger is named `file_failures_stale` (lines 406-407 also say `files_failures_stale`).
  - quote: ``set_thumbs_version`/`set_borders_version`, `files_failures_stale`, `retry_failures``
  - evidence: crates/catalog/src/baseline.sql:831 `CREATE TRIGGER file_failures_stale`.
- L136 [wrong-value] Almost every cite in the map (lines 136-156) has drifted, and several symbols changed. Thumbs: `Failed::of(&JobFailed)` now classifies by `pg_jobs::failure::Class` (no io::Error downcast); fold 302, Unwritten 308, Writing 354, run_while 430; `batched` is now `batched_feed` (731); `Catalog::open` is now `Catalog::open_for(.., Role::Pool, "thumbs.pass")` (453). Placeholders: no `is_unreadable`/`is_recorded`. Pipeline (4330 lines): run 1200, run_timed 1736, Read 266 (File|Streamed|Gather), read_error 2569, batched 2251; Options has no budget; `FileTooLarge` is an io::ErrorKind in jobs/src/source.rs:97. App: JOB_STOP_WAIT library.rs:42; App::stop 343, shutdown 375; desktop/src/lib.rs:290-293. work.rs: `pending_import_sql(volumes)` is #[cfg(test)] at 329; OWED_PLACEHOLDERS is in cursors.rs:77. ledger.rs 157/209/224. writers.rs 1169/1437/1550. lifecycle.rs 181/481/524. notice.rs: FilePass 508 (`code()` is `key()`), UnreadableFiles 1013, Part 1303. ImportStats import/src/lib.rs:181.
  - quote: `**Cite map (rebase; the findings above were read before the refactor, the lines moved):**`
  - evidence: Greps at HEAD 96717839 of each symbol, as listed in the problem.
- L175 [missing-path] `video/src/unopened.rs` was deleted in 3ee33730. Video now reports `pg_video::Error::Unreadable { source: ReadFailed }`, and `MakeError::of_video` maps it to `MakeError::Unreadable(ReadFailed)`. The replacement has effectively been done, using `pg_platform::file::ReadFailed`. Lines 162, 203-204 and 545 say the same, as does Critical files 608.
  - quote: `**Replace** `pg_video::Unopened` (a newtype over `io::Error`, `video/src/unopened.rs`; `pg-video` already depends on `pg-platform`) by `pg_platform::Unreadable``
  - evidence: git show 3ee33730 --stat: crates/video/src/unopened.rs | 19 -; crates/render/src/maker.rs:135 `Unreadable(ReadFailed)`, :146 `pg_video::Error::Unreadable { source, .. } => MakeError::Unreadable(source)`.
- L205 [status-stale] The typed read error already exists. `pg_platform::file::ReadFailed(io::Error)` is the read marker, and `pg_jobs::failure::Failed` carries a `Class` (Panic/Read/Data/Other). `pipeline::read_error` makes a `Class::Read`, and every pass tests `e.is_read()` or `Failed::of(&e)`. No pass downcasts to io::Error any more, and the decoder-io::Error bug is fixed and tested.
  - quote: `The passes replace their **four** copies of `downcast_ref::<io::Error>()``
  - evidence: crates/platform/src/file.rs:20-48 ReadFailed; crates/jobs/src/failure.rs:17-30 Class; pipeline.rs:2569-2578 read_error -> Class::Read; borders/src/lib.rs:433, import/src/hashes.rs:286, import/src/lib.rs:472 `is_read()`; thumbs/src/lib.rs:269-276 and placeholders.rs:533 `Failed::of`; git grep "downcast_ref::<io::Error>" -- crates: only catalog/rebuild.rs and writeback/error.rs; test a_failure_is_classified_by_its_class (thumbs/src/lib.rs:1312).
- L210 [status-stale] The edge is already there (line 526 also calls it "a recorded addition").
  - quote: `Add `analysis -> platform` to   `tools/crate-layers.txt` (the line is `analysis: codec metadata model video``
  - evidence: tools/crate-layers.txt:47 `analysis: codec metadata model video platform span`.
- L214 [wrong-value] The module list has changed. `console` and `memory` are gone, and `append`, `backoff`, `diag`, `live`, `mft`, `mounts`, `readers` and `sampler` are new. `backoff` is already "one policy for every retry".
  - quote: `the crate's modules are `args audio clock console dir dirs dll drive file memory message names native picker priority   process sqlite testing volume``
  - evidence: crates/platform/src/lib.rs:4-29.
- L219 [wrong-behavior] Only the lane planner calls `pg_platform::drive::unplugged` (lanes.rs:146, 155); scan does not. Its definition is now at drive.rs:54, and `unplugged_code` at 59-73.
  - quote: `so scan and the coordinator (`lanes.rs:179,183`) keep one table`
  - evidence: git grep "unplugged(" -- crates/library crates/scan -> lanes.rs:146,155 only; crates/platform/src/drive.rs:54-73.
- L231 [wrong-behavior] Writeback's check has been reworked. `folder_present(&self, catalog, file_id, drives: &MountTable)` delegates to `folder_away`, which reads the folder through the mount table and probes on its own thread with `PROBE_WAIT`. It returns `None` on a catalog error, which counts as an attempt, so it is not `Err(_) => true`. Its caller is at l.475 and `self` is used. Line 176 makes the same claims.
  - quote: `(`writeback/src/lib.rs:470-475`: it reads `catalog.file_folder(file_id)` (`catalog/src/lookup.rs:40`) and tests   `disk_path(catalog.rules(), &p).is_dir()`, `Err(_) => true`; `self` is unused; the one caller is l.442)`
  - evidence: crates/writeback/src/lib.rs:640-642 folder_present, :650-680 folder_away (`Err(e) => ... return None`, thread `write-folder-check`), :475 caller; catalog/src/lookup.rs:77 file_folder.
- L176 [renamed-or-moved] `NEXT_READY` is now `NEXT_READY_REFERENCE`, a test-only reference. The queue picks jobs by `READY_PROBE` probes per attempt class.
  - quote: ``catalog/src/queue.rs` has `MAX_ATTEMPTS`, `write_failed(job, msg, offline)` (offline = attempts +0) and `NEXT_READY` back-off`
  - evidence: crates/catalog/src/queue.rs:41 MAX_ATTEMPTS = 5, :415 write_failed, :167-175 probes, :474 NEXT_READY_REFERENCE, :1041 "The old single query".
- L192 [wrong-value] The F1 test is now at line 1387 (line 591 also cites `lib.rs:700`).
  - quote: `(`crates/thumbs/src/lib.rs:700`; it was `:687` when this was written)`
  - evidence: crates/thumbs/src/lib.rs:1387 `fn a_file_that_doesnt_decode_is_recorded_and_one_unread_is_not`.
- L241 [missing-symbol] No test has that name. The existing classification test is `a_failure_is_classified_by_its_class` (added 2026-11-22). The other cited lines (687, 543, 626, 743) have also moved: the stopped-pass test is at 1129, the pass-error test at 1268, F1 at 1387 and placeholders_follow at 1442.
  - quote: `Edits to existing tests: `a_failure_is_classified_by_its_type` (planned) (`thumbs/src/lib.rs:653-669`)`
  - evidence: crates/thumbs/src/lib.rs:1312 `fn a_failure_is_classified_by_its_class`; git log -S -> 389d81f8 2026-11-22; lib.rs:1129, 1268, 1387, 1442.
- L245 [missing-symbol] `is_unreadable` and `is_recorded` no longer exist. Placeholders classify with the shared `Failed::of` and `Failed::recorded`.
  - quote: ``placeholders.rs:164-179` (`is_unreadable`: any plain `io::Error`/`MakeError::Unreadable`, counted, nothing recorded;`
  - evidence: git grep "fn is_unreadable\|fn is_recorded" crates/thumbs: none; crates/thumbs/src/placeholders.rs:533 `let failed = Failed::of(&e);`; thumbs/src/lib.rs:250-299 (shared by both passes).
- L248 [renamed-or-moved] `held` moved to `pg_platform::testing::held`; pg-testkit no longer has it.
  - quote: `a held file (`pg_testkit::held`)`
  - evidence: crates/platform/src/testing.rs:11 `pub mod held;`; git log --diff-filter=D -- crates/testkit/src/held.rs -> eade9866 2026-11-12.
- L253 [missing-symbol] `pending_sql` and `pending_in` (thumbcache/src/reader.rs) were deleted when BM 4.6 landed. The thumbs work is now `pg_thumbs::pending::work`: a keyset walk of `files_present_order` per volume (`Catalog::thumb_walk_page`) or an id-order merge of `thumb_candidates` with the cache's entries. The `+f.volume` fix, the progress_handler for `pending_in` (line 263), the 5.4 thumbs `pending_sql` rewrite (447-460), the query-measurement table (491-507) and the EXPLAIN pins at `reader.rs:146-179` all target code that no longer exists.
  - quote: `The independent query fix: `+f.volume` in the full-pass `pending_sql``
  - evidence: git grep "fn pending_sql\|fn pending_in" -- crates: none; crates/thumbs/src/pending.rs:1-17; BOUNDED_MEMORY_PLAN.md:1633-1635 ("Delete the legacy path: pending_in and pending_for") and 263-266 Built.
- L267 [status-stale] The shutdown link is partly built. `App::stop` stores `job_left_running`, and `shutdown` passes it to `Catalogs::close(job_running)`, which drops the connections without the merge. `thumbs.close()` still runs unconditionally. `desktop/src/app.rs` does not exist. The front end's sequence (desktop/src/lib.rs:290-293) is `pg_desktop_core::worker::stop(); pg_desktop_core::app::stop(); drop(engine); pg_desktop_core::app::shutdown();`.
  - quote: ``desktop/src/app.rs:59-65` only logs it;   `desktop/src/lib.rs:212-214` is `app::stop(); drop(engine); app::shutdown();``
  - evidence: crates/app/src/app.rs:343-358 (job_left_running), :375-398 (thumbs.close() at 385; catalogs.close(job_running) at 394); git ls-files crates/desktop/src (no app.rs); crates/desktop/src/lib.rs:290-293.
- L285 [wrong-behavior] All five production passes now use `pipeline::batched_feed` (cursor-fed), so `batched` has no production caller. The observer and tick therefore have to be built in `batched_feed`/`run_feed`. `cli/src/borders.rs` is gone (the CLI crate was removed), and crop's `pipeline::run` calls are at crop/src/lib.rs:451 and 739. `Options` has no `budget` (line 288).
  - quote: ``batched` (l.381) is a wrapper with `None` and a no-op, so its 5 production callers (`borders:136`,   `hashes:56`, `import/lib:94`, `placeholders:99`, `thumbs:343`)`
  - evidence: git grep "pipeline::batched_feed(": borders/src/lib.rs:505, import/src/hashes.rs:161, import/src/lib.rs:337, thumbs/src/lib.rs:731, thumbs/src/placeholders.rs:303; jobs/src/pipeline.rs:2251 batched, 2328 batched_feed, 1248 run_feed; dce78ba0 removed crates/cli; 14856c5f removed Budget.
- L296 [missing-symbol] `BUDGET_WAIT` was removed together with `Budget`.
  - quote: `the pool's only timed wait is the reader-side `BUDGET_WAIT` 50 ms`
  - evidence: git grep BUDGET_WAIT -- crates: no hits; 14856c5f.
- L356 [status-stale] `Import::run` now calls `files_read(FilePass::Import, s.unreadable, s.complete)`. `Hashes::run` folds the import's reads into its own count, and its duplicates-off branch calls `files_read` too. The cache-off Thumbs skip (line 370) also calls `files_read(Thumbs, 0, true)` already. `FilePass::code()` is now `key()`.
  - quote: `Today `Hashes::run` posts under `FilePass::Import` (`passes.rs:177`), `Import::run` (`passes.rs:130-149`) posts nothing, and `Hashes::run` returns before `files_read` when duplicates is off`
  - evidence: crates/library/src/passes.rs:392, 409-412, 427-430 ("said as one count"), 533-537; crates/model/src/notice.rs:522 `pub fn key`.
- L355 [renamed-or-moved] The notice text moved to the wording crate on 2026-11-23. Line 577 has the same stale cites. Also, `cli/src/report.rs` (line 365) is gone with the CLI, and `passes_of` moved to crates/desktop-library/src/notices.rs:222.
  - quote: ``client/src/text/notice.rs:208-219`, `text.ftl:333-341``
  - evidence: crates/wording/src/notice.rs:272 `Notice::UnreadableFiles { pass, count, drives }`; crates/wording/locales/en/text.ftl:456-464; 8e96dbd4 deleted client text; dce78ba0 removed crates/cli; git grep "fn passes_of" -> crates/desktop-library/src/notices.rs:222.
- L427 [wrong-behavior] The production worklists are now keyset cursors (catalog/src/cursors.rs), with a per-row probe after each page. `pending_import_sql`, `borders_from` and `hashes_from` are `#[cfg(test)]` reference statements, and `retry_errors` with its UNION branch is gone (Retry marks failed files pending). An EXISTS in `pending_files!` would therefore not reach the passes. The back-off has to go in the cursors' probes (and in `OWED_PLACEHOLDERS`, now in cursors.rs). Line 439's `retry_errors` override no longer exists.
  - quote: `added   to `pending_files!` (`sql.rs:132-142`, used by `pending_import_sql(retry_errors, volumes)`, `work.rs:51-67``
  - evidence: crates/catalog/src/cursors.rs:1-16 ("The probe runs after the page, not in the page's WHERE"); work.rs:327-360 `#[cfg(test)] pending_import_sql(volumes)`, borders_from, hashes_from; 11ee8f67 "retry_errors and its UNION branch go"; BOUNDED_MEMORY_PLAN.md:1469 D5.
- L440 [wrong-behavior] The thumbcache no longer reads the catalog at all: it has no ATTACH, and `pg_thumbs::pending` reads each database on its own connection. There is no `thumb_folders` view. The catalog's thumb views (in baseline.sql) are `thumb_clock`, `thumb_sources`, `thumb_high_water`, `thumb_file_ids` and `thumb_volumes`. A `cat.thumb_backoff` view read by the cache therefore has no reader. The exclusion and due list belong in `pending::work`'s catalog reads (`thumb_candidates`, `thumb_walk_page`, `thumb_failures_among`).
  - quote: `**Thumbs views** (the thumbcache reads the catalog "through views alone", its manifest's header comment, `schema.rs:185`, and   does not depend on `catalog`; today's three views are `thumb_sources``
  - evidence: crates/thumbcache/Cargo.toml header ("It reads no catalog table or view ... nothing here names the catalog"); crates/thumbs/src/pending.rs:15-17; crates/catalog/src/baseline.sql:516-546; b33cf639 "streamed merges with no ATTACH".
- L462 [wrong-behavior] The lane's idle wait now uses one deadline: the busy retry or the failure backoff, whichever is earlier (`waker.wait_for(deadline, reason)`). Cites have moved: BUSY_RETRY lane.rs:28, wait lane.rs:163-169, `Waker::wait_for` service.rs:138, `Woke` service.rs:90-96, `catalog: Option<Catalog>` lane.rs:146.
  - quote: ``let idle = (!self.busy().is_empty()).then_some(BUSY_RETRY); if waker.wait(idle) == Woke::Quit { return; }``
  - evidence: crates/library/src/lane.rs:163-169 (`let busy = ...; let backoff = failure_backoff(failures); let deadline = earliest(busy, backoff); let woke = waker.wait_for(deadline, reason);`); crates/jobs/src/service.rs:132-138.
- L476 [contradiction] NOTIFICATIONS_DESIGN.md:296 is about `has_new`. The relevant text is at :303 and says the opposite: "panics are already held back by the existing `first_failed` rule in `thumbs::run`". The code does not hold Panicked/Undecodable back (thumbs/src/lib.rs:640-643), so it is that doc that is wrong, and this cite misreads it. Line 510's `NOTIFICATIONS_DESIGN.md:296,351,357` is also off target.
  - quote: `the doc   claims at `NOTIFICATIONS_DESIGN.md:296` already say panics are not held back`
  - evidence: docs/reference/NOTIFICATIONS_DESIGN.md:296 (has_new), :303 ("panics are already held back by the existing first_failed rule"); crates/thumbs/src/lib.rs:640-643.
- L482 [wrong-value] The 15 s place TTL is gone (VOLUME_OFFLINE step 12; the coordinator now reacts to drive events). So the "~15 s + 10 s" bound here and the "within ~25 s" at line 631 no longer hold. `RETIRE_WAIT` 10 s is still current.
  - quote: `an unplugged drive's lane is retired (<= ~15 s probe TTL + `RETIRE_WAIT` 10 s)`
  - evidence: docs/plans/VOLUME_OFFLINE_PLAN.md:112 (step 12 Done: PLACE_TTL and Probed::at gone); crates/library/src/coordinator.rs:53 RETIRE_WAIT = 10 s; no PLACE_TTL in crates.
- L538 [status-stale] Most of 5.5 has been built. Import already leaves a `Class::Read` file pending. `ImportStats` already has `unreadable` and `complete`, plus `guard_rejected` and `stopped`, and `Import::run` already calls `files_read(Import, ..)`. Only the cap and spacing (`io_attempts`) remain. The "Interim" rule (line 548) is therefore already broken: Import is now in exactly the "pending with no give-up" state it warns against. AUDIT has no D.2.
  - quote: `**5.5 Import pass (before 5.1; recorded in AUDIT D.2).** `import::store` (`import/lib.rs:157-194`) stops sending every `Err` to `store_failure` (l.178)`
  - evidence: crates/import/src/lib.rs:181-200 (ImportStats), :469-479; crates/library/src/passes.rs:392; git show 3ee33730:crates/import/src/lib.rs:95,195,242.
- L169 [contradiction] The rewritten AUDIT plan says the opposite: there are no background rescans, and change detection belongs to the NTFS_MFT_SCAN plan. The "Dropped as superseded" item at lines 579-580 relies on those rescans ("NotFound rows wait for them").
  - quote: `| Rescans                   | AUDIT B.7: rescan every root at start, a cheap idle check, a slow full rescan (6 h)`
  - evidence: docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md:37 "Scans run when a folder is added or the user asks for a rescan. There are no background rescans; change detection is the NTFS_MFT_SCAN_PLAN's."
- L170 [contradiction] AUDIT now lists the Flusher under "Not built, and why": no per-item write failure has been reproduced, and a batch failure is a round error. Saying 5.2's observer "lands with it" (and lines 91-92 and 273-278) assumes a Flusher that was rejected. The open item at line 597 ("who owns Flusher") is answered.
  - quote: `| `Flusher`                 | AUDIT C.5: a `Flusher` in `jobs/pipeline.rs` beside `batched` wrapping `flush``
  - evidence: docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md:142-145 "Flusher ... no per-item write failure has been reproduced ... A batch failure is a round error."
- L168 [renamed-or-moved] AUDIT has no B.2/B.7. It now says the idle-work probe is not needed, and that item 5's retry-due work "will need a timer of its own; it is not built". The lane's wait already combines the busy retry with a failure backoff. The same stale section names appear in the amendments at lines 511-513.
  - quote: `| Wake                      | AUDIT B.2/B.7: one deadline table in the runner (replaces `BUSY_RETRY`); `Catalog::idle_work()` includes the earliest `next_try_at``
  - evidence: docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md:146-151; crates/library/src/lane.rs:163-169.
- L512 [wrong-value] AUDIT has no D.2 any more. `TO_10` is in DECODE_ONCE_PLAN.md 3.3 (heading "Migration TO_10"), and the correct target is the v5 migration file, not `TO_18`. The AUDIT amendments listed here (B.2/B.7, E.2) refer to sections that were removed.
  - quote: `AUDIT D.2 migration number `TO_10` -> `TO_18``
  - evidence: docs/plans/DECODE_ONCE_PLAN.md:407 `### 3.3 Migration TO_10`; BACKGROUND_JOB_AUDIT_FIXES.md headings (1,2,5,6,7,8,10).
- L566 [wrong-value] Work items now carry `Location`s; full paths are made only at the edges (85ae532f), so `item.path` does not exist as written. The cites have moved: `Catalog::roots()` roots.rs:95, `is_under` rules.rs:364, `covering_root` types.rs:137. The breaker design's FFmpeg `process` cites (lib.rs:362, import:113, hashes:73) have drifted too.
  - quote: `` (`work.parts(item.path)[0]`; `Catalog::roots()` at `roots.rs:53-55`, `rules.is_under` at `model/src/rules.rs:281`;   `covering_root` is `pub(crate)` at `catalog/src/types.rs:123` ``
  - evidence: 85ae532f "Locations everywhere above the system calls: full paths made only at the edges"; crates/catalog/src/roots.rs:95; crates/model/src/rules.rs:364; crates/catalog/src/types.rs:137.
- L601 [missing-path] The Critical files list names paths that no longer exist: `crates/video/src/unopened.rs`, `crates/desktop/src/{app,notices}.rs` (notices is now crates/desktop-library/src/notices.rs), `crates/client/src/text/notice.rs`, `crates/client/locales/en/text.ftl` (now crates/wording/...) and `crates/cli/src/report.rs` (crate removed). `unreadable.rs` is redundant with `pg_platform::file::ReadFailed`. It also omits the files where the work now lands: `crates/thumbs/src/pending.rs`, `crates/catalog/src/cursors.rs`, `crates/catalog/src/migrations/`, `crates/catalog/src/baseline.sql`, `crates/jobs/src/failure.rs`.
  - quote: ``crates/platform/src/{unreadable,errors,drive}.rs` (new/changed)`
  - evidence: git ls-files crates/video/src (no unopened.rs), crates/desktop/src (bridges, lib, shell, test_hooks), crates/wording; dce78ba0 (CLI removed); crates/platform/src/file.rs:24.
- L632 [missing-symbol] `serial_drives` and the lanes' serial parameter were removed. A single lane (`VolumeSet::All`) now arises only when the planner makes one lane, for example when a root's place is unknown or there is only one drive.
  - quote: `with `serial_drives` on, the single lane keeps   `VolumeSet::All``
  - evidence: 11ee8f67 "serial_drives and the serial parameter of the lanes go"; git grep serial_drives -- crates: none; crates/library/src/lanes.rs:41-48, 70-73 (`lane_volumes(single, ..)`).
- L523 [wrong-value] The doc, wasm and machete steps are now at tools/lint.py:45 (wasm check), :57 (cargo doc) and :58 (machete). Boundaries is at :90-92.
  - quote: `*Lint/doc rules* (`tools/lint.py:25-28`)`
  - evidence: tools/lint.py:45, 57-58, 90-92.
- L186 [wrong-value] The line cites have drifted: stop_within service.rs:237, Runner::stop runner.rs:214, Lanes::stop coordinator.rs:768, JOB_STOP_WAIT library.rs:42 (used at 292). The app also uses JOB_STOP_WAIT for writer stops (964, 988, 1031). Similar drift runs through 5.2 (`wait_for_writers` lib.rs:85, `is_busy` error.rs:324, `set_busy_timeout` core.rs:183) and 5.4 (`file.rs:24-46` now holds `ReadFailed`).
  - quote: ``Runner::stop(timeout)` and `service.stop_within(timeout)` (`jobs/src/service.rs:120`, tested at l.174-208) already take   the timeout; only the app wrapper hardcodes the private `JOB_STOP_WAIT` (`app/src/library.rs:34`, used at 177)`
  - evidence: crates/jobs/src/service.rs:237; crates/library/src/runner.rs:214; crates/library/src/coordinator.rs:768; crates/app/src/library.rs:42, 292; crates/catalog/src/lib.rs:85; crates/catalog/src/error.rs:324; crates/catalog/src/core.rs:183.
- L597 [status-stale] This is answered. The rewritten AUDIT plan has no migration slice: it hands read-error retry and the attempt counter to this plan, and it rejects the Flusher.
  - quote: `- Whether the audit's migration slice (which would own `io_attempts`) lands before this change, and who owns `Flusher`.`
  - evidence: docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md:11-14, 142-145.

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

- L1527 [status-stale] Several of the plan's targets have since been built by other work. The point lane exists. Every 'Catalog reads -> point lane' target has moved to it (Part 3's 'point-lane conversions'). Edits, saved views, the session and the preferences are written off the Qt thread on an ordered worker. The log has a writer thread. Preferences `get` no longer waits on a save. wal_autocheckpoint=0 with an end-of-work PASSIVE checkpoint is in (2b).
  - quote: `Nothing in this plan is built: Parts 1 to 6 are designed`
  - evidence: crates/app/src/point.rs (added 3ee33730); crates/desktop-core/src/worker.rs ('window-writes' thread); crates/desktop-gallery/src/gallery/edits.rs:36,146,180,226,270 worker::run; crates/log/src/pipeline/file.rs:6-12 (pg-log-writer); crates/app/src/store.rs:91-104; crates/catalog/src/schema.rs:159
- L1147 [wrong-behavior] The screenshot harness no longer calls QCoreApplication::quit. Since 1b361db7 (2026-11-21) every harness exit is QCoreApplication::exit, which does not go through the quit event or onClosing.
  - quote: ``QCoreApplication::quit`, which the screenshot harness calls (`cpp/screenshot.cpp:186`, `:211`), and the quit Qt makes`
  - evidence: crates/desktop-shared/cpp/screenshot.cpp:176, :189, :215 `QCoreApplication::exit(...)`; `git show 1b361db7` replaces `QCoreApplication::quit();` with `QCoreApplication::exit(settled ? 0 : 1);`
- L1228 [wrong-behavior] The harness has no `QCoreApplication::quit` left. All three of its exits are `QCoreApplication::exit`, at different lines, so the premise that it 'calls a Shell invokable before its QCoreApplication::quit' has no call to hook. The path is also now under desktop-shared.
  - quote: `Its `exit(1)` at `:174` does not go through the quit event;`
  - evidence: crates/desktop-shared/cpp/screenshot.cpp:176, :189, :215
- L1140 [wrong-behavior] The session save is no longer written on the Qt thread. `persist` returns a job that `execute` hands to `worker::run`. `SaveLastFile` reads the stamp on the point lane, and the preference is then written on the worker.
  - quote: `written synchronously today`
  - evidence: crates/desktop/src/shell.rs:145-150 (persist), :798-799 (worker::run(job)), :188-198 (remember_shown on point lane), :180-186 (remember -> worker::run)
- L1139 [wrong-value] The line references are stale. onClosing is at Main.qml:210 and onCurrentChanged at :209 (line 1191 cites `Main.qml:137`). The flush is controller.rs:689-703 with `fire` at :705-730, not :509-535 or :509-523. Deadlines::drain is deadlines.rs:71-75; 64-68 is handle_timeout. Shell::flush is shell.rs:392-395.
  - quote: ``onClosing` runs `shell.flush()` (`desktop/qml/Main.qml:138`)`
  - evidence: crates/desktop/qml/Main.qml:209-210; crates/client/src/controller.rs:689-730; crates/client/src/controller/deadlines.rs:71-75
- L1190 [wrong-value] The controller line references in 'While waiting' are stale. Also, the session save is now armed by more than a current-item change: a Select and the grid's step, first and last keys arm it too.
  - quote: `(`controller.rs:292`)`
  - evidence: controller.rs:415-418 (CurrentChanged arms SaveSession), :438-441 (Select), :552-554 (step keys); FolderSpelled :460-469; the start gate's applied view :511-517; listing_event :650-672 (SaveSession at :668)
- L1212 [wrong-value] The keep-working references are stale. The flush is controller.rs:689-703. `open_list` is :487-490 and `listing_now`, which calls `open_list(false)`, is :733-737.
  - quote: `(`controller.rs:512-517`)`
  - evidence: crates/client/src/controller.rs:487-490, :689-703, :733-737
- L1260 [wrong-value] The save-now references are stale. The session save and the last-file save it goes with are at controller.rs:713-718. A query typed is applied to the listing at once in `listing_event`, at :651-658, not at :301-304.
  - quote: `(`controller.rs:532-535`)`
  - evidence: crates/client/src/controller.rs:713-718, :651-658, :425-428
- L1163 [contradiction] The list of edits made in a closure queued to the model is incomplete: verdicts (SetVerdict, SetVerdictInViewer) and the fix mark (ToggleFix) are too. The references are also stale: shell.rs:889-916 and gallery::post at crates/desktop-gallery/src/gallery.rs:88-97.
  - quote: `Rate, turn and the border mark are made in a closure queued to the model`
  - evidence: crates/desktop/src/shell.rs:889-916 (Rate, SetVerdict, ToggleFix, Turn, ToggleBorderMark, SetBorderMark via gallery::post); crates/app/src/edit.rs:42,47 (set_verdict, set_fix)
- L1166 [wrong-value] The references are stale. gallery.rs now lives in pg-desktop-gallery: post is at :88-97, its no-model branch at :92-95, and Initialize at :99. The failed queue is ignored in pump::deliver_from (`let _ = thread.queue(...)`, desktop-core pump.rs:56). The ShellRust::default cited at line 1219 is shell.rs:48-75, not :36-56.
  - quote: ``gallery::post` discards a closure when there is no model and ignores a failed queue`
  - evidence: crates/desktop-gallery/src/gallery.rs:88-99; crates/desktop-core/src/pump.rs:50-57; crates/desktop/src/shell.rs:48-75
- L1197 [wrong-value] The QML line references are stale. Escape is handled at ModalOverlay.qml:29 and the backdrop click at :37. The three shortcuts are GlobalShortcuts.qml:28-45. Both files are in crates/desktop-shared/qml.
  - quote: `(`ModalOverlay.qml:22`, `:30`)`
  - evidence: crates/desktop-shared/qml/ModalOverlay.qml:29, :35-37; crates/desktop-shared/qml/GlobalShortcuts.qml:28-45
- L1242 [wrong-behavior] A user's inbox writes (mark, dismissal, Clear all, Retry) are journaled to a file before they are acknowledged. They are replayed at the next start, not abandoned. Only posts and the other non-user ops are dropped after the 5 s drain. The step-5 note at line 1303 ('The inbox abandons what it cannot write within its 5 s drain') needs the same qualification.
  - quote: `and is abandoned if it cannot be written within the inbox's 5 s drain, as today;`
  - evidence: crates/app/src/inbox.rs:60-66 (journal, Writer::replay), :113 JOURNAL_FILE; crates/app/src/inbox/journal.rs added a5c9b239 (2026-11-27)
- L1247 [renamed-or-moved] gui_app.cpp moved to desktop-shared, and the QGuiApplication is now made at line 108.
  - quote: `The app is a plain `QGuiApplication` (`cpp/gui_app.cpp:77`).`
  - evidence: crates/desktop-shared/cpp/gui_app.cpp:102-108
- L1265 [wrong-value] The last-file save first reads the file's stamp on the point lane. Its preference is then changed in memory and written on the window-writes worker. No preferences writer exists. The cited lines are stale.
  - quote: `(the last-file save is a preferences write, `shell.rs:99-102`)`
  - evidence: crates/desktop/src/shell.rs:180-186 (remember: prefs().change + worker::run), :188-198 (remember_shown: point().stamp_of)
- L1277 [wrong-value] The references are stale. busy_of is at crates/desktop-shared/cpp/screenshot.cpp:79-121. The Shell's `pending` it asks for is shell.rs:384-386 (core pauses, inbox idle, failed_files::loading()), not shell.rs:242-244, which is now list_shown.
  - quote: `Its settle check does not see pending commands or the mark's timer (`screenshot.cpp:79-112`,`
  - evidence: crates/desktop-shared/cpp/screenshot.cpp:79-121; crates/desktop/src/shell.rs:384-386, :239-243
- L1281 [wrong-value] The live reload now deletes the root at line 176. The directory listing and watch cited at line 1449 (`:64-68`) are now at :143-161.
  - quote: `deletes the root (`cpp/live_reload.cpp:95`)`
  - evidence: crates/desktop/cpp/live_reload.cpp:176 `delete root;`, :143-161 QFileSystemWatcher/entryList
- L1287 [wrong-behavior] Today's shutdown first stops the window-writes worker, which writes what is queued, and only then runs app::stop, drop(engine) and app::shutdown, at different lines.
  - quote: `Today `crates/desktop/src/lib.rs:212-214` runs `app::stop()`, then `drop(engine)``
  - evidence: crates/desktop/src/lib.rs:290-293 (`worker::stop(); app::stop(); drop(engine); app::shutdown();`)
- L1300 [wrong-behavior] Today's app::stop is at app.rs:343-358, and after the library it also stops the point lane. Step 4 lists the point lane as a separate later step, but today it stops inside step 2.
  - quote: ``app::stop()`, as today (`crates/app/src/app.rs:148-154`)`
  - evidence: crates/app/src/app.rs:343-358 (yandex.stop, reading.stop, library.stop, point.stop)
- L1301 [renamed-or-moved] providers.cpp moved to desktop-search, and ~Provider is now at :164-176 with waitForDone at :174. The Yandex provider is a separate class whose destructor does not wait for its pool. pump.rs is now crates/desktop-core/src/pump.rs, and its threads are still detached (`.map(drop)`). Line 1446 cites the same stale `cpp/providers.cpp:131-136`.
  - quote: `(`crates/desktop/cpp/providers.cpp:131-136`)`
  - evidence: crates/desktop-search/cpp/providers.cpp:164-176, :241-249; crates/desktop-core/src/pump.rs:138-163
- L1303 [wrong-behavior] Today's app::shutdown is at app.rs:375-399. It first stops the drives' watcher (mount_watch.stop(), :383), then the thumbnail cache (:385), the forwarder (:387-391), the inbox (:393, inbox close at inbox.rs:640-648), and then closes the catalogs (:396). The step lists no mount watcher and cites stale lines.
  - quote: ``app::shutdown` (`app.rs:160-177`)`
  - evidence: crates/app/src/app.rs:375-399; crates/app/src/inbox.rs:640-648
- L1308 [wrong-value] The Library::stop and tend references are stale. stop and stop_within are at library.rs:291-304, tend at :233 (doc :125), and the job's stop wait at :303 (doc :172). tend also returns at once while `slot.stopping` is set (:234), so it cannot restart the write-back during the stop.
  - quote: `(`crates/app/src/library.rs:166-171`)`
  - evidence: crates/app/src/library.rs:233-235, :291-304
- L1319 [wrong-behavior] Catalogs::close is now at catalogs.rs:83-109. When the job outlived its stop it drops the connections without the merge, so it neither waits out the busy timeout nor removes the WAL (856bea70, IMPORT_FAILURES row B). That contradicts 'as the timeout does today' for TRUNCATE at line 1316.
  - quote: `(`crates/app/src/catalogs.rs:53-61`)`
  - evidence: crates/app/src/catalogs.rs:76-109; crates/app/src/app.rs:394-396 (job_still_running -> close(job_running))
- L1328 [wrong-value] STOP_WAIT is now at yandex.rs:119 and JOB_STOP_WAIT at library.rs:42.
  - quote: `2 s (`STOP_WAIT`, `crates/app/src/yandex.rs:102`)`
  - evidence: crates/app/src/yandex.rs:119; crates/app/src/library.rs:42
- L1334 [wrong-behavior] The Yandex images now have their own provider. Its pool only decodes: a request waiting for a download is held by a job and a waiter, not by a thread. ~YandexProvider does not wait for its pool (UI-213). So no waitForDone waits on a network fetch.
  - quote: `while a Yandex pool job can be in a network fetch (`crates/desktop/src/providers.rs:99`)`
  - evidence: crates/desktop-search/cpp/providers.cpp:233-249; crates/desktop-search/src/providers.rs:154-157 (load_yandex, waiter)
- L1335 [wrong-behavior] Today the write-back's stop is bounded too. Library::stop_within waits at most JOB_STOP_WAIT (5 s) for the writer, then 5 s for the job. The listed waits therefore omit a 5 s wait, and 'together about 12 s' undercounts today's path.
  - quote: `write-back's join, whose waiting `write` calls end within the 4 s grace but whose image write in progress does not (it`
  - evidence: crates/app/src/library.rs:288-304 ('waiting at most `wait` for the writer and then `wait` for the job'); crates/writeback/src/lib.rs:323-325
- L1344 [renamed-or-moved] Since 1aa9ab10 (2026-12-05) the desktop crate is split into area crates, so most crate-less paths in the Inventory no longer resolve under crates/desktop/src. Examples: gallery/* (desktop-gallery), library.rs, notices.rs, folders.rs, failed_files.rs and log_model.rs (desktop-library), animation.rs, video_source.rs and video_player.rs (desktop-media), yandex.rs and filters.rs (desktop-search), picker.rs, settings.rs and controller.rs (desktop-shared), and app.rs and pump.rs (desktop-core). The cpp/ files moved the same way. gallery/state.rs no longer exists.
  - quote: `is under `crates/desktop/src`.`
  - evidence: `git log --diff-filter=A` on crates/desktop-gallery/src/lib.rs -> 1aa9ab10; `git ls-files crates/desktop/src` lists only bridges, lib.rs, shell.rs, test_hooks.rs
- L1352 [missing-symbol] `resolved` and `resolved_part` no longer exist. The window's app module (now crates/desktop-core/src/app.rs) has post, observe, observe_result, observe_in and observe_result_in.
  - quote: ``app.rs` `post`, `resolved`, `resolved_part``
  - evidence: crates/desktop-core/src/app.rs:33-62; `git grep 'fn resolved'` finds nothing
- L1354 [wrong-value] Inbox::post is now at inbox.rs:495 and logs through `log`, which takes the `logged` mutex at :682. The log line goes out through the tracing pipeline, whose file writes run on the pg-log-writer thread, so 'Part 5's log thread takes that over' already holds.
  - quote: `(`crates/app/src/inbox.rs:341-343`)`
  - evidence: crates/app/src/inbox.rs:425, :495-497, :678-693; crates/log/src/pipeline/file.rs:6-12
- L1356 [wrong-value] Inbox::retry is now at inbox.rs:597-599 and takes the wake as its `then` closure. notices.rs retry is at crates/desktop-library/src/notices.rs:825-833.
  - quote: ``inbox.rs:408-412``
  - evidence: crates/app/src/inbox.rs:597-599; crates/desktop-library/src/notices.rs:832
- L1358 [wrong-behavior] The window now calls library().start() on the window-writes worker. Start resolves one trigger (Trigger::Status), and through the pool it reads the pending scans and the temp leftovers, so it does read the catalog.
  - quote: `it starts the job and write-back threads and queues two inbox clears; it opens no catalog itself`
  - evidence: crates/desktop-library/src/library.rs:251-261 (worker::run start); crates/app/src/library.rs:174 (notices.resolve(Trigger::Status)), :556-577 (with_catalog pending_scans, retry_leftovers)
- L1364 [status-stale] This is already the case. `JsonStore::change` updates and clones under the `current` lock and releases it. The file write runs later under a separate `order` lock, so `get` never waits for the disk. The cited line is stale: get is at store.rs:85-90.
  - quote: `Part 5 keeps that lock free of I/O`
  - evidence: crates/app/src/store.rs:85-104, :121-140
- L1368 [wrong-value] The inbox references are stale. subscribe and `first` are at inbox.rs:634-636, idle at :652-655, and the listing read at :628-630. The writer holds `work` around its condvar wait at :1017-1031 and :1220-1235 and for bookkeeping at :1258. The listing swap is at :1311. The Yandex subscribe is crates/desktop-search/src/yandex.rs:246. The facts still hold.
  - quote: ``shared.work` (`inbox.rs:467`)`
  - evidence: crates/app/src/inbox.rs:628-655, :1017-1031, :1220-1235, :1258, :1311
- L1377 [status-stale] with_details no longer reads synchronously. It is in crates/desktop-gallery/src/bridges/gallery_state.rs:237. On a miss it asks the Reader asynchronously (`app::session().details`) and shows Loading until the reply arrives. refresh_derived is model.rs:428 and refresh_viewed :461. The memo of two entries (line 1379) is the `details` Vec at gallery_state.rs:122-125.
  - quote: ``gallery/state.rs` `with_details``
  - evidence: crates/desktop-gallery/src/bridges/gallery_state.rs:122-133, :234-269; crates/desktop-gallery/src/gallery/model.rs:428, :461
- L1378 [status-stale] fresh_entry is gone. Grid::arrive now returns Arrival::Reloading, and the edited files are read on the point lane (`point().entries`). refresh_turned reads through the Reader (`session().entries`).
  - quote: ``gallery/state.rs` `fresh_entry``
  - evidence: crates/client/src/grid.rs:162-169, :435-459; crates/desktop-gallery/src/gallery/model.rs:184-201; crates/desktop-gallery/src/gallery/edits.rs:93-118
- L1380 [status-stale] The animation, video and Yandex `file_path` reads (lines 1380-1382) already go through the point lane.
  - quote: ``animation.rs` `restart``
  - evidence: crates/desktop-media/src/animation.rs:113; crates/desktop-media/src/video_source.rs:44; crates/desktop-search/src/yandex.rs:149 (`point().file_path`)
- L1383 [status-stale] load_roots and rescan (lines 1383-1384) already read the roots on the point lane. The rescan's scans are recorded and queued on the worker (scan_roots). The cited app line `crates/app/src/library.rs:327-329` is now LibraryService::rescan at :853-857, which the window no longer calls.
  - quote: ``library.rs` `load_roots``
  - evidence: crates/desktop-library/src/library.rs:126-138, :496-510; crates/app/src/library.rs:853-871
- L1385 [status-stale] The saved-view rows (lines 1385-1387) are done. Views holds the saved views in memory, read once at open on the point lane. view_names and apply_view are lookups in memory. Save and delete run on the worker, and the names are applied with a ticket (shell.rs:564-585). Core::new takes the start reads that App::start_reads made on the point lane at open.
  - quote: ``shell.rs` `view_names``
  - evidence: crates/app/src/views.rs:1-7, :33-44; crates/desktop/src/shell.rs:209-224, :564-585, :733-746; crates/desktop-shared/src/controller.rs:41-67; crates/app/src/app.rs:197-203
- L1388 [status-stale] SaveLastFile and reveal_folder (lines 1388-1389) already use the point lane: `Point::stamp_of` and `Point::roots`. The replies are handled as the Target column says.
  - quote: ``catalogs().stamp_of` (`shell.rs:129`)`
  - evidence: crates/desktop/src/shell.rs:188-198 (point().stamp_of), :677-721 (point().roots, reveal_above)
- L1391 [wrong-behavior] Grid::arrive no longer calls a synchronous fresh_entry. It returns Arrival::Reloading with the ids, which are read on the point lane, and Grid::reloaded finishes the list.
  - quote: ``Grid::arrive` reloads the edited ids (`crates/client/src/grid.rs:282-292`) through the`
  - evidence: crates/client/src/grid.rs:162-169, :435-459; crates/desktop-gallery/src/gallery/model.rs:184-201
- L1398 [status-stale] Rotate, rating, border mark, saved views and the session save (lines 1402-1406) no longer write on the GUI thread: each runs on the window-writes worker. The table also leaves out the verdict and fix-mark edits (edit().set_verdict, set_fix), which are written the same way. Only remove_folder still writes on the Qt thread.
  - quote: `### Catalog writes on the GUI thread → commands`
  - evidence: crates/desktop-gallery/src/gallery/edits.rs:36-39, :146-147, :180-181, :226-230, :270-274; crates/desktop/src/shell.rs:564-577, :794-799
- L1402 [wrong-value] LibraryService::turn is at library.rs:876-880, where it queues the rotation and wakes the writer. wake_writer is at :315-320.
  - quote: ``wake_writer` (`crates/app/src/library.rs:176-180`, `:339``
  - evidence: crates/app/src/library.rs:315-320, :876-880
- L1407 [wrong-behavior] add_path already runs off the GUI thread, on its own 'add folder' thread. add_folder calls pg_library::folders::add_folder (normalize, check_folder, add_root). It may re-read the drives and retry, records the scan request, and then queues the scan.
  - quote: `normalize and `check_folder`, then `add_root`, then `Runner::scan``
  - evidence: crates/desktop-library/src/library.rs:400-412; crates/app/src/library.rs:637-702; crates/library/src/folders.rs:38-40
- L1408 [wrong-behavior] The removal has been reworked (1feb8dbd, 2026-11-19). remove_folder runs Catalog::begin_removal in one transaction, then park_removal, stop_scans_under and wake_removals. The background removal job hides and deletes in short batches. There is no outer roots read, remove_root or Runner::folder_removed on this path. With no library running, the whole removal runs on the caller (the Qt thread).
  - quote: `then `Runner::folder_removed` with the root's path`
  - evidence: crates/app/src/library.rs:760-783; crates/catalog/src/removal.rs:1-20, :140; crates/desktop-library/src/library.rs:464-494; `git grep folder_removed` finds nothing
- L1414 [wrong-behavior] The add's probes no longer run on the GUI thread, since add_path spawns an 'add folder' thread. The references are stale: add_path is desktop-library library.rs:400, add_folder is app library.rs:637, normalize_path is pg_platform::names, called at crates/library/src/folders.rs:39, and check_ntfs is crates/scan/src/refusal.rs:44.
  - quote: `(`crates/platform/src/dir.rs:117` onward). All of that is file or volume I/O, on the GUI thread today, inside the`
  - evidence: crates/desktop-library/src/library.rs:400-412; crates/library/src/folders.rs:38-40; crates/scan/src/refusal.rs:44-66
- L1421 [wrong-behavior] The store no longer holds the get lock across I/O. `change` releases it before the write, `Save::write` serializes and fsyncs under a separate `order` lock, and an overtaken save is not written. The window's preference writes (settings, shell persist, last file) run on the window-writes worker. The Yandex save writes its folder on its own save thread. Most of the Target is done; only a dedicated writer drained in app::shutdown is not.
  - quote: ``JsonStore::update` holds its lock across the serialize and the fsync (`crates/app/src/store.rs:51-55`)`
  - evidence: crates/app/src/store.rs:91-140; crates/desktop-shared/src/settings.rs:30-35; crates/desktop/src/shell.rs:170-186; crates/app/src/yandex.rs:724-730
- L1422 [status-stale] The log crate is now a tracing pipeline. An emitter hands its record to a bounded queue, and one writer thread (pg-log-writer) writes it; the panic path writes synchronously. crates/log/src/lib.rs has 17 lines and crates/log/src/file.rs no longer exists. The fatal exit is now lib.rs:367-375.
  - quote: `takes the ring lock (`crates/log/src/lib.rs:269`)`
  - evidence: crates/log/src/lib.rs (17 lines); crates/log/src/pipeline/file.rs:5-12; crates/desktop/src/lib.rs:367-375
- L1423 [status-stale] There is no pg_log::subscribe and no ring any more. The log view reads the run file on its own 'log view' reader thread and delivers to the Qt thread.
  - quote: `**The log panel**: `pg_log::subscribe()` (`log_model.rs:112-113`)`
  - evidence: crates/desktop-library/src/log_model.rs:1-10, :117-145; `git grep subscribe crates/log/src` finds none
- L1424 [wrong-value] The picker references are stale. start_for is at crates/desktop-shared/src/picker.rs:46-52, and the canonicalize is in pg_platform::picker::start_folder at :48-52. Yandex start_folder is at crates/app/src/yandex.rs:688-695. The non-native listing on line 1425 is at :106 and :197, and the native dialog on line 1440 is at :91.
  - quote: ``picker.rs:53` canonicalizes (`crates/platform/src/picker.rs:44-50`)`
  - evidence: crates/desktop-shared/src/picker.rs:46-52, :91, :106, :197; crates/platform/src/picker.rs:48-52; crates/app/src/yandex.rs:688-695
- L1426 [wrong-behavior] HeightCell moved to crates/library/src/shared.rs:99-111. A change now wakes the lanes without stopping a round (wake_all(false, "height")). The thumbnail pass ends after its batch on its own. request_stop is at crates/jobs/src/control.rs:351.
  - quote: `takes a mutex and stops a running pass (`HeightCell::set`, `crates/library/src/runner.rs:57-76``
  - evidence: crates/library/src/shared.rs:30-33, :99-111; crates/library/src/runner.rs:205-207, :389-395; crates/library/src/coordinator.rs:738-747
- L1427 [missing-symbol] The window no longer calls a global set_paused or is_paused. The Library panel pauses one lane with set_lane_paused(number, paused), a command rather than a toggle.
  - quote: `**`set_paused`, `is_paused`**`
  - evidence: crates/desktop-library/src/library.rs:540-549; crates/desktop/qml/Main.qml:644; crates/library/src/runner.rs:355-357
- L1429 [wrong-behavior] The turned branch now calls `library.wake_turned()`. It takes the write-back's slot mutex to take the turned ids, then `Runner::wake_files`, which wakes only those volumes' lanes through the coordinator. It no longer calls wake_job, request_stop or wake_up.
  - quote: `**`wake_job()`** in `on_pass`'s `turned` branch (`library.rs:142-144`)`
  - evidence: crates/desktop-library/src/library.rs:331-336; crates/app/src/library.rs:322-326; crates/library/src/coordinator.rs:751-758
- L1428 [wrong-value] save_crops is now called at crates/desktop-gallery/src/gallery/edits.rs:318. It goes to Lanes::request_crop through Runner::save_crops (runner.rs:237).
  - quote: `**`save_crops`** (`gallery/edits.rs:124`)`
  - evidence: crates/desktop-gallery/src/gallery/edits.rs:318; crates/library/src/runner.rs:237-239
- L1430 [status-stale] The rescan's scans already run on the window-writes worker (scan_roots). Runner::folder_removed no longer exists.
  - quote: `**`Runner::scan`** after `rescan``
  - evidence: crates/desktop-library/src/library.rs:504, :532; crates/app/src/library.rs:862-871
- L1431 [wrong-value] The status references are stale. status() is called at crates/desktop-library/src/library.rs:364 and :379. LibraryActivity status takes the slot at crates/app/src/library.rs:391-396, and tend is at :233.
  - quote: `(`library.rs:166`, `:193`)`
  - evidence: crates/desktop-library/src/library.rs:364, :379; crates/app/src/library.rs:233, :391-396
- L1432 [wrong-value] The Yandex references are stale. start is called at crates/desktop-search/src/yandex.rs:198, save at :643, and poll at :260 and :491. In the app crate, start is at :543-560, save at :702-730 (the folder's preference is now written on the save's own thread), and poll with take_dead at :616-619.
  - quote: ``search().start` (`yandex.rs:102`, from `search_file` and `search_command_line`)`
  - evidence: crates/desktop-search/src/yandex.rs:198, :260, :491, :643; crates/app/src/yandex.rs:543-560, :616-619, :702-730
- L1433 [wrong-behavior] Since 34fff7f5 (2026-11-28), dropping a Player no longer joins its thread. Drop sets `stop` and closes the sink under the control lock. The thread is detached and ends at its next check. frame_sink.rs:20-23 now says the sink's methods may be called from any thread.
  - quote: `joins the player's thread, which may be inside `std::fs::read``
  - evidence: crates/render/src/player.rs:42-44, :81, :97-105; crates/desktop-media/src/frame_sink.rs:20-26
- L1434 [wrong-value] The video file is now opened through pg_platform::file::player_handle, with a Windows and a non-Windows variant, called from crates/desktop-media/src/video_player.rs:14-20. The Not-traced item at line 1616 names the same stale `File::open`.
  - quote: ``File::open` (`crates/platform/src/file.rs:164-166`, the Windows variant; the other is not checked)`
  - evidence: crates/platform/src/file.rs:391, :404; crates/desktop-media/src/video_player.rs:14-20; crates/desktop-media/cpp/video_source.cpp:47-60
- L1438 [wrong-value] Copy calls clipboard copy_text at crates/desktop-library/src/notices.rs:768. clipboard.cpp is in desktop-shared.
  - quote: ``setText` (`notices.rs:441`, `cpp/clipboard.cpp:12-13`)`
  - evidence: crates/desktop-library/src/notices.rs:768; crates/desktop-shared/cpp/clipboard.cpp:12-13
- L1441 [wrong-value] The startup references are stale. The gpu_thread join is at lib.rs:267-273. The PipeWire probe is `prefer_pulseaudio_if_pipewire_fails` at :159. Config::from_env is at :193. The log setup is `pg_log::pipeline::install` at :162 with attach_log at :199, and pg_log::init no longer exists. panic_log is now `pg_desktop_core::panic_log::install` at :200, and app::open is at :221. Line 1561 cites the same stale :194-197.
  - quote: `the `gpu_thread` join after QML load (`crates/desktop/src/lib.rs:194-197`),`
  - evidence: crates/desktop/src/lib.rs:159, :162, :193, :199-200, :221, :267-273
- L1447 [wrong-value] The window's controller module is now crates/desktop-shared/src/controller.rs. The file is created at :75, and the records are written at :83-84 (init) and :88-100, with update records at :168-172.
  - quote: ``PG_RECORD`'s file creation (`controller.rs:57`)`
  - evidence: crates/desktop-shared/src/controller.rs:75, :83-100, :168-172
- L1515 [wrong-value] The Reader's release of its page cache after each job is now at reader.rs:225-230.
  - quote: `(`crates/app/src/reader.rs:183`)`
  - evidence: crates/app/src/reader.rs:225-230 (`c.release_memory()`)
- L1521 [wrong-behavior] The figure was measured with the rating on the GUI thread. Ratings and the other edits now run on the window-writes worker. The write still waits for the hold, but the Qt thread does not. The text presents this as current.
  - quote: `A GUI write waits for the whole hold.`
  - evidence: crates/desktop-gallery/src/gallery/edits.rs:143-152 (set_rating via worker::run); crates/desktop-core/src/worker.rs:1-3
- L1523 [wrong-behavior] The start state's reads are now made on the point lane when the app opens (App::start_reads). Core::new only takes their results, plus an in-memory views lookup.
  - quote: `- The start-state read (`Core::new`) runs before the first frame.`
  - evidence: crates/app/src/app.rs:197-203, :309-311; crates/desktop-shared/src/controller.rs:41-73
- L1536 [wrong-behavior] Shell::later does not use deliver_from. It is #[track_caller] and calls pump::deliver, which takes the location through the caller chain. Only gallery::post calls deliver_from.
  - quote: `through `deliver_from` (`Shell::later`, the grid's `post`)`
  - evidence: crates/desktop/src/shell.rs:1023-1026; crates/desktop-gallery/src/gallery.rs:87-91
- L1558 [wrong-behavior] The window's removal no longer runs remove_root as one transaction. It runs begin_removal and then the removal job's hide and delete batches, each a short transaction (SWEEP_BATCH). The remove_root figures therefore do not describe how long a removal holds the writer today.
  - quote: ``remove_root` is measured in debug only.`
  - evidence: crates/catalog/src/removal.rs:5-17; crates/app/src/library.rs:760-783; crates/catalog/src/roots.rs:223-233
- L1567 [wrong-value] The catalog crate now has about 365 #[test] functions, compared with 165 at 3ee33730, so 'about 250' does not match the current count.
  - quote: `about 250 catalog tests that each gain a file and a writer thread`
  - evidence: `git grep -c '#\[test\]' -- crates/catalog` sums to 365 at HEAD, and 165 at 3ee33730
- L1602 [status-stale] The removal already runs in short idempotent transactions: begin_removal, hide_pages batches, drive_removals batches and the final marker step. A crash leaves the marker, and the next drive finishes. A re-add is refused while a removal is pending. The open question is now only how these steps order against the plan's one writer.
  - quote: `- **Removing a folder in shorter transactions.** With one writer, the order of the removal's steps is the queue's order.`
  - evidence: crates/catalog/src/removal.rs:1-20; crates/app/src/library.rs:690-697 (a pending removal refuses the add)
- L1610 [status-stale] This is already in the code with tests, since 1b361db7 (2026-11-21). begin_scan returns Error::RootRemoved and writes nothing. The test at line 1112 already exists in this form.
  - quote: ``begin_scan` refuses a folder that is no longer a root (R7).`
  - evidence: crates/catalog/src/roots.rs:251-255, tests at :1068 and :1688
- L1112 [status-stale] The catalog half of this test exists. begin_scan on a removed root returns RootRemoved, with tests in roots.rs. Only the window-level ordering of the rescan and the removal is new.
  - quote: `- **A scan for a folder that is no longer a root** (Part 4) is refused, in both orders of the rescan and the removal.`
  - evidence: crates/catalog/src/roots.rs:1068, :1688 (assert begin_scan -> Error::RootRemoved)
- L1123 [status-stale] Two of these tests already exist outside the plan. The store test covers an overtaken save not being written, and the log crate's tests cover the run file and panics.
  - quote: `- **Part 5:** two preferences saves queued together leave the newer on disk; the log thread's lines are on disk after a`
  - evidence: crates/app/src/store.rs:198 `a_save_overtaken_by_a_later_one_is_not_written`; crates/log/tests/run_file.rs, panic_once.rs
- L1130 [status-stale] reexport.rs was already deleted in 8e96dbd4 (2026-11-23), and crates/app/src has no `pub use pg_catalog`.
  - quote: `- R10's moves to `pg-model`, the removal of `reexport.rs`, and its check: no `pub` item of `pg_app` names a `pg-catalog``
  - evidence: `git log --diff-filter=D -- '*reexport.rs'` -> 8e96dbd4; `git grep 'pub use pg_catalog' -- crates/app/src` finds nothing
- L1629 [wrong-value] rebuild.rs:119-120 is now back_up's doc comment. The rebuild runs checkpoint_truncate on the old file at its start (rebuild.rs:1199), switches it to journal_mode=DELETE, builds the new file in rollback-journal mode, and closes that file at :1413-1414.
  - quote: `The rebuild ends with `wal_checkpoint(TRUNCATE)` and a close (`rebuild.rs:119-120`)`
  - evidence: crates/catalog/src/rebuild.rs:1196-1204, :1394-1414
- L1635 [wrong-value] In the locked rusqlite fork, total_changes is at src/lib.rs:1078. 1064 is `changes()`. The locked revision also changed after 3ee33730 (ac441bb8 to 6f5c6dab), though busy.rs:55 and hooks/mod.rs:389 are unchanged.
  - quote: ``total_changes()` is exposed (`src/lib.rs:1064`)`
  - evidence: Cargo.toml:175 rev 6f5c6dab; ~/.cargo/git/checkouts/rusqlite-*/6f5c6da/src/lib.rs:1078 (and ac441bb:1078)
- L1638 [wrong-behavior] pg-catalog now holds process-wide mutexes: the write gates in transaction.rs (from 8689275a, 2026-12-01), the cache registry and CATALOG_FILES. Each recovers from poisoning with unwrap_or_else(PoisonError::into_inner), so the safety point holds, but the literal claim does not.
  - quote: `holds no mutex a panic could poison`
  - evidence: crates/catalog/src/transaction.rs:102, :113, :128-130; crates/catalog/src/cache.rs:16, :71-73; crates/catalog/src/core.rs:118, :127

**Owner decisions:**

- {"line":1311,"question":"When the job outlived its stop, should the plan's writer still run TRUNCATE at close? Today's code drops the connections without merging in that case.","context":"Since 856bea70, Catalogs::close(job_running=true) skips the merge, so it no longer waits out the busy timeout on the job's readers (crates/app/src/catalogs.rs:76-101, app.rs:394-396). The plan's step 6 and the bound table still say the writer runs wal_checkpoint(TRUNCATE) and gives up after 5 s."}
- {"line":1224,"question":"Should the screenshot harness quit through the quit event again (so the close's decision and onClosing see it), or should the plan treat QCoreApplication::exit as a way out that skips the close and the flush?","context":"Since 1b361db7 the harness ends with QCoreApplication::exit everywhere (crates/desktop-shared/cpp/screenshot.cpp:176, :189, :215). The plan's 'A quit is requested' design, the table row 'a quit is requested (harness, ...)' and 'Other ways out' all assume a quit()."}
- {"line":1299,"question":"Is the window-writes worker (crates/desktop-core/src/worker.rs) the plan's command thread in embryo, to be extended with coalescing and acks, or does Part 1 replace it? And where does worker::stop(), which today runs first at lib.rs:290, sit among the shutdown's steps?","context":"Edits, saved views, the session and the preferences are already written in order on one 'window-writes' thread that is drained at exit. The plan's step 1 (the command thread) and the Inventory's 'today' columns do not mention it."}
- {"line":1082,"question":"Should Part 1's writer, with its edit/service/job classes, replace the in-process write gate pg-catalog now has, or build on it?","context":"crates/catalog/src/transaction.rs:97-102 (8689275a, 2026-12-01) makes a file-backed catalog's write transactions take FIFO turns at a per-file gate before the SQLite lock, with yields after 1 s. That orders writes inside the process in arrival order, without the plan's classes."}
- {"line":1341,"question":"Should the Inventory be rewritten to the current state, with done rows removed or marked, or kept as the 2026-11 snapshot with a dated note?","context":"Most rows in 'Catalog reads -> point lane', most in 'Catalog writes', and the Preferences, Logging, log panel, animation join, add-probe, rescan and turned-wake rows have changed or been done since the inventory was taken. The section's opening sentence ('Every site on the GUI thread today') no longer holds."}

## MERGE_PLAN.md 1-207

agent ac8c647d4009a5aa2

**Summary:** The design itself is still unbuilt, as the doc says: there is no pg-merge, stacks table or MergeDialog. But the code it leans on has moved. The schema is at v4 with three migrations, readers list links instead of files, Entry is 80 bytes rather than 56, the words live in pg-wording, the scan entry point is mis-named, and the Linux check now covers the desktop. The status line also points at the wrong section, so roughly a dozen concrete statements are stale.

- L5 [broken-link] §12 is "Risks, and what is still open". The user's choices are in §13 "Choices still for you".
  - quote: `The few choices left to the user are in §12.`
  - evidence: docs/plans/MERGE_PLAN.md:180 '## 12. Risks, and what is still open'; :198 '## 13. Choices still for you'.
- L3 [stale-commit-or-date] The commit exists, but much of the code the doc describes has changed since then. The catalog schema has gone from v1 to v4 with three migrations. Files and links were split (ae11be8c, 2026-12-03). Entry grew from 56 to 80 bytes. Several statements below are now wrong, so the header vouches for content that is out of date.
  - quote: `> Record: content as of commit `d4908be4`, 2026-11-23.`
  - evidence: git cat-file -e d4908be4 succeeds. git log d4908be4..HEAD touches crates/catalog/src/baseline.sql, browse/read/tree.rs and browse/read/scope.rs (ae11be8c, 77a8c4ec, f1474f86, 2d4cdcc0 and others). crates/model/src/versions.rs:62 CATALOG_SCHEMA_VERSION = 4.
- L52 [wrong-behavior] §11 names tools/merge_measure.py as the reference. That tool also requires the reverse direction's ratio to be at least 1.3: the other piece's best must beat its own second-best by 1.3 too. The doc only states the forward ratio and mutuality.
  - quote: `A link is accepted only if the best is clearly    better than the second-best (ratio ≥ 1.3), and the piece is the other piece's best in that direction (mutual).`
  - evidence: tools/merge_measure.py:125 `if ratio >= reject and back_ratio >= reject and back == i:`
- L54 [wrong-behavior] The reference tool also refuses a layout where two pieces land on the same cell. Step 4 does not list this refusal, and neither does the list of refusal names at line 62.
  - quote: `A conflicting position, or a piece not    reached, refuses the layout.`
  - evidence: tools/merge_measure.py:158-159 `if len(set(pos.values())) != len(pieces): return None`.
- L81 [wrong-behavior] The app's listing no longer calls list_grid. It calls Catalog::listed_grid, which returns the list plus the hidden-reject count R from the same transaction. list_grid is now used only by tests and benches.
  - quote: `The grid's list is loaded whole (`list_grid`, no `LIMIT`) and replaced   on each listing.`
  - evidence: crates/app/src/reader.rs:324 `c.listed_grid(&folder, recursive, &query, sort)`; crates/catalog/src/browse/read/grid.rs:178-186.
- L84 [wrong-value] The list of taken keys misses S, which the viewer now binds to Find similar. The list already counts viewer-only keys (H, K, L, M, Z), so S belongs in it. G and J are still free.
  - quote: `B, F, H, K, L, M, N, R and Z are taken.`
  - evidence: crates/client/src/keys.rs:265 `Key::Letter('S') if shown.still && mods.plain() => Viewer::FindSimilar`. Added after the record commit, in 74f4fbff (2026-11-27).
- L90 [renamed-or-moved] pg-client has no text module. The words moved to their own crate, pg-wording (crates/wording), in 8e96dbd4. That commit is dated 2026-11-23 03:12, earlier the same day as the record commit d4908be4.
  - quote: `The words go in `pg-client`'s `text` module.`
  - evidence: git show --stat 8e96dbd4: crates/{client/src/text.rs => wording/src/lib.rs}, crates/{client/src/text => wording/src}/notice.rs, locales moved to crates/wording/locales/en/. crates/client/src/lib.rs lists no text module. crates/model/src/notice.rs:3 'worded by `pg-wording`'.
- L98 [missing-symbol] There is no LibraryService::scan, and there was none at the record commit either. add_folder first records the scan request in the catalog (record_scans) and then calls Library::scan. LibraryService::scan_roots does the same for a rescan. Also, the job lives in pg-library, and pg-app depends on pg-library, so the job cannot call pg-app's LibraryService at all. From pg-library the scan is requested with Runner::scan (lanes.request_scans), and the request must also be recorded in the catalog so it survives a quit.
  - quote: `After the write, the job calls the same `LibraryService::scan` on that root that `add_folder` calls.`
  - evidence: crates/app/src/library.rs:349 `Library::scan`; :689-694 add_folder calls record_scans then library.scan; :862 `LibraryService::scan_roots`. crates/library/src/runner.rs:219-221 `Runner::scan` → lanes.request_scans. crates/app/Cargo.toml:16 depends on pg-library.
- L101 [wrong-behavior] Scans now have two more triggers. At start, the app walks the scan requests left recorded in the catalog. The window can also rescan a single library folder (rescan_root). The conclusion that a file outside a scanned folder is never seen still holds.
  - quote: `scans run only on add-folder and   rescan (checked in `crates/app/src/library.rs` and the scan queue).`
  - evidence: crates/app/src/library.rs:556-567 'The scans asked for before the app quit are walked now'; crates/desktop-library/src/library.rs:515-538 rescan_root → scan_roots(vec![path]).
- L111 [status-stale] MIGRATIONS is no longer empty. It holds three migrations (v2 placeholder marks, v3 deferred DDL, v4 link triggers), and CATALOG_SCHEMA_VERSION is 4. The stacks migration would be the fourth, making version 5. Each migration's SQL is a file under crates/catalog/src/migrations/ named for the version it makes.
  - quote: `The catalog schema is frozen at baseline version 1, and `MIGRATIONS` is empty, so this is the first   migration:`
  - evidence: crates/catalog/src/schema.rs:95-102; crates/model/src/versions.rs:62 `CATALOG_SCHEMA_VERSION: i64 = 4`; crates/catalog/src/migrations/v2_placeholder_marks.sql, v3_deferred_ddl.sql, v4_link_triggers_unsorted.sql.
- L115 [wrong-behavior] Since files and links were split, every reader lists links, not files. A file with two present hard links is two entries. The grid and facets read SCOPE_FROM (mfolders × links × files), and the tree counts links per folder. The shared predicate must therefore join through l.file_id. The grid's hidden-reject count R is a further pass over the scope, which needs the same predicate (it goes through scope, so it is covered if the predicate lives there).
  - quote: `Three readers list files, each with its own filter, so the hiding goes in all three through one shared   predicate (a `NOT EXISTS` on `stack_members` for a file that is not a root):`
  - evidence: ae11be8c 'Catalog: files and links split, every reader on links'; crates/catalog/src/browse/read/scope.rs:12-13 SCOPE_FROM; crates/model/src/grid.rs:20-22 'An entry is a link'; grid.rs:211-229 R pass.
- L118 [wrong-behavior] FOLDER_SIZES lists no files. It reads only the folders table to size the tree's buffers, so it needs no hiding predicate. The only file-listing query in tree.rs is FOLDER_COUNTS, which now counts present links per folder.
  - quote: `the folder tree counts (`FOLDER_COUNTS`, `FOLDER_SIZES` in `browse/read/tree.rs`), which do not use `scope`.`
  - evidence: crates/catalog/src/browse/read/tree.rs:11-13 FOLDER_COUNTS counts from `links WHERE missing = 0`; :20-22 FOLDER_SIZES is `... FROM folders` (a size hint).
- L119 [contradiction] The tree count includes rejected files, but the grid list leaves them out under the reject hide, which is on by default. These counts therefore already disagree whenever a file is rejected, and the planned agreement test has to account for that. The same claim is repeated at line 163.
  - quote: `A test checks that the facet total, the tree count and the grid length agree with stacks present.`
  - evidence: crates/catalog/src/browse/read/tree.rs:8-10 'the rejected ones included: the tree counts what is on disk, while the grid's list leaves the rejects out under the hide rule'; e032bdf7 'the hide is on by default'.
- L120 [wrong-value] Entry is now 80 bytes, and the size is asserted in code. It gained link, content_gen, turns_queued, volume, verdict, fix and other fields. Its fields total 79 bytes, padded to 80, so one extra u8 still fits without growing it, but the 56-byte figure and the measuring method are out of date.
  - quote: ``Entry` is 56 bytes (measured by compiling against `pg-model`). A copy of its field list with one extra   `u8` also measures 56, so a one-byte badge field fits.`
  - evidence: crates/model/src/grid.rs:72-76 'The fields come to 79 bytes, padded to 80' and `assert!(size_of::<Entry>() == 80)`.
- L146 [wrong-behavior] The tool generates no images at all. It reads the image files given on the command line, so none of the three test images is "generated by it". The wording suggests the flat-black and line-art images are produced by the tool. Only the tests (tools/test_merge_measure.py) generate images: a gradient and a flat grey, not black or line art.
  - quote: `(Flat black and line art are reproducible with the tool; the rendered-text image is not generated by it.)`
  - evidence: tools/merge_measure.py:234 `parser.add_argument("images", nargs="+")`, :206-224 `_load` opens the given path; no generator in the file. tools/test_merge_measure.py:11-22 gradient() and flat(value=128).
- L149 [wrong-value] Entry is now 80 bytes. The code that line measured has changed materially, but the doc still states 56 as current.
  - quote: ``Entry` is 56 bytes.`
  - evidence: crates/model/src/grid.rs:76 `assert!(size_of::<Entry>() == 80, ...)`.
- L177 [wrong-behavior] The Linux check covers the desktop too. The pg-dev image ships a Qt kit, and docker/check.py runs `cargo test --workspace` (members = crates/*, desktop included), the QML lint and the QML tests.
  - quote: `the Linux check in `pg-dev` (it covers every crate except the desktop app)`
  - evidence: docker/check.py:92-95 Qt kit check and QML lint; :111-113 `cargo test --workspace ...`; :125 'QML tests (tools/qmltest.py)'. Cargo.toml:3 `members = ["crates/*"]`. docker/Dockerfile:45 QMAKE.
- L189 [wrong-value] An entry is now 80 bytes, so the largest folder's list is about 4.4 MB, not 3 MB.
  - quote: `About 56 bytes per entry, so 55,517 entries is about 3 MB.`
  - evidence: crates/model/src/grid.rs:76 (80 bytes); 55,517 × 80 = 4,441,360 bytes.

**Owner decisions:**

- {"line":108,"question":"Files and links are now split, and the grid lists links: a hard-linked file is two entries. Should a stack still group files (stack_members.file_id, as planned), so every link of a member is hidden and every link of the root is shown? Or should it group links?","context":"ae11be8c split files and links. crates/model/src/grid.rs:20-22 says a list and a selection are keyed by link, while a rating, a turn or a write goes to the file. The plan's schema (§8) keys stacks by file_id and was written before the split."}
- {"line":115,"question":"Should stacked members be left out of the catalog's trigger-kept `counts` row (files/present totals read by the status and the work totals), or only out of the grid, facets and tree?","context":"crates/catalog/src/counts.rs (added in 8689275a, after the record commit) keeps a counts row with files and present totals that the status reads. §3 says counts must match what is shown, and §8 lists only three readers."}
- {"line":88,"question":"Should the merge refusal be an event notice, as planned, or a transient one (a toast and a log record only)? The notice model now has a transient lifecycle for feedback on what the user just did.","context":"crates/model/src/notice.rs module docs: Lifecycle has event, transient, state and ledger, where 'a transient is a toast and a log record only (feedback on what the user just did)'. The plan makes merged, refused and failed all events."}

## LANGUAGES.md 1-467

agent a7b660a9d3ea07e37

**Summary:** The doc is badly out of date. It describes the tree at 898b709 (2026-11-12): since then the seam moved to pg-wording (crates/wording, 8e96dbd4), the CLI and cli.ftl were removed (dce78ba0), and the desktop was split into area crates (1aa9ab10). Most paths, line numbers and counts in sections 3 to 5, the Inventory and the Sources are wrong, and several open items have since landed: the Words buttons, the caption, the log letters, the typed Yandex reasons, WTFPL's removal, the link fixes and words.count. The design decisions about the CLI and where the formatter lives need the owner's rethink.

- L3 [stale-commit-or-date] The header vouches for the content as of 3ee33730, but the content wasn't true even at that commit. At 3ee33730 the seam was already `crates/wording` (`git ls-tree 3ee33730` lists crates/wording/src/words.rs and has no cli.ftl), and the CLI crate had already been removed. Since then the desktop was split into area crates (1aa9ab10, 2026-12-05). Nearly every path and line in sections 3 to 5 is now wrong.
  - quote: `> Record: content as of commit `3ee33730`, 2026-11-28.`
  - evidence: git log --follow: crates/client/src/text/words.rs was renamed to crates/wording/src/words.rs in 8e96dbd4 (2026-11-23); dce78ba0 (2026-11-25) 'Headless driver replaces the CLI'; 1aa9ab10 (2026-12-05) 'Split the desktop app into area crates'.
- L9 [status-stale] The working-tree caveats are long gone: the changes were committed in 56bd08c. Several of the files named no longer exist (`text.rs`, `text/cli.rs` and `cli.ftl`), and the rest have moved to other crates.
  - quote: `That tree has uncommitted changes to `keys.rs`, `text.rs`, `text/cli.rs`, `text/message.rs`, `gallery/model.rs`, `notices.rs`, `keymap.rs`, `ui.ftl` and `cli.ftl` (git status)`
  - evidence: git status is clean; crates/client/src/text.rs, crates/client/src/text/cli.rs and cli.ftl are absent from `git ls-files`; text.rs is now crates/wording/src/lib.rs and message.rs is crates/wording/src/message.rs.
- L15 [other] Correct, but the cited item now says the seam is built in `crates/wording/locales/en/*.ftl`, which contradicts this doc's `crates/client` paths elsewhere.
  - quote: `Fluent is the engine for the app's own words, with `fluent-bundle` 0.16 and `unic-langid`. The decision is recorded in `docs/reference/REFACTOR_DESIGN.md` (section 2, item 11, "Localisation")`
  - evidence: docs/reference/REFACTOR_DESIGN.md:37: 'Built. Fluent ... with `crates/wording/locales/en/*.ftl` and the `Words` facade in QML.'
- L18 [wrong-behavior] The seam is now the std crate `pg-wording` (crates/wording/src/lib.rs, words.rs, message.rs, notice.rs). `pg-client` is `no_std` and holds no words. The lint's wasm32 check is at tools/lint.py:45 and covers only pg-model and pg-client, so the seam is not checked for wasm32.
  - quote: `The seam lives in `pg-client` (`crates/client/src/text.rs`), which compiles for `wasm32-unknown-unknown` in the lint job (`tools/lint.py:21`).`
  - evidence: crates/client/src/lib.rs:3-5 ('no_std ... Its words are `pg-wording`'s'); crates/wording/Cargo.toml name = "pg-wording"; tools/lint.py:45 `cargo check -p pg-model -p pg-client --target wasm32-unknown-unknown`.
- L19 [wrong-value] The notice module docs now say this at notice.rs:1-4 and :18-21, and the ids have the `msg-` prefix. The rule is unchanged.
  - quote: `(`b5797ccf^:docs/temp/NOTIFICATIONS.md:10-12`, `crates/model/src/notice.rs:1-12`)`
  - evidence: crates/model/src/notice.rs:1-4 and :18-24 ('`msg-notice-<code>-title`').
- L20 [wrong-value] The line numbers have moved: the gated target is now at WEB_CLIENT.md:40-41 and the verdict at :46-49.
  - quote: `The web client's frontend is the shared QML app, gated on a phone check (`docs/webclient/WEB_CLIENT.md:35-36, 44-47`).`
  - evidence: docs/webclient/WEB_CLIENT.md:40 '**Target, gated:** one shared QML frontend...'; :46 '- **Frontend: one shared frontend, the QML app...'.
- L28 [renamed-or-moved] The locale folder is now crates/wording/locales/.
  - quote: `` Locale folders under `crates/client/locales/<tag>/`, registered in one table ``
  - evidence: git ls-files: crates/wording/locales/en/text.ftl, ui.ftl; crates/client has no locales folder.
- L43 [wrong-value] There are now two files, not three: cli.ftl was removed with the CLI. They live in crates/wording, and the entry counts have changed.
  - quote: `The English words are three Fluent files compiled in with `include_str!`: `crates/client/locales/en/text.ftl`, `ui.ftl` and `cli.ftl` (`crates/client/src/text/words.rs:10-16`). They hold 209, 155 and 41 entries respectively`
  - evidence: crates/wording/src/words.rs:10,13 (ENGLISH and ENGLISH_UI only); `grep -c '^[a-z][a-z0-9-]* *='` gives text.ftl 310 and ui.ftl 268; cli.ftl was deleted in dce78ba0.
- L44 [wrong-value] The line numbers in words.rs have moved.
  - quote: `(`words.rs:18-21`, `english()` at `words.rs:31-46`). The language tag is the literal `"en"` (`words.rs:33`).`
  - evidence: crates/wording/src/words.rs:15-18 is the thread_local, :28-52 is english(), and :30 is the "en" literal.
- L45 [wrong-value] The call has moved to line 33. The same `words.rs:36` reference is repeated at lines 122, 143 and 319.
  - quote: ``set_use_isolating(false)` is called (`words.rs:36`)`
  - evidence: crates/wording/src/words.rs:33 `bundle.set_use_isolating(false);`
- L46 [wrong-value] The comment is still wrong (phase 0 item still open), but it is now on line 34 with the call on line 35. The same 'words.rs:37' reference is repeated at lines 72, 157, 430 and 440.
  - quote: ``add_builtins()` registers Fluent's builtins (`words.rs:38`). The comment on that line mentions `NUMBER()` and `DATETIME()``
  - evidence: crates/wording/src/words.rs:34 '// NUMBER() and DATETIME(), for an entry that formats its number'; :35 add_builtins.
- L48 [wrong-value] The behaviour is unchanged, but the lines have moved.
  - quote: ``shown(id, args)` (`words.rs:60-68`) returns the id when there is no entry or no value, and it discards the resolver's error list (`words.rs:64-65`).`
  - evidence: crates/wording/src/words.rs:73-81 shown(); :77-78 the errors vec is discarded.
- L49 [wrong-value] The lines have moved.
  - quote: `set by `set_pseudo` (`words.rs:23-28`), read in `shown` (`words.rs:67`), and applied to the whole line after formatting (`pseudo()` at `words.rs:72-89``
  - evidence: crates/wording/src/words.rs:21 static PSEUDO, :24-26 set_pseudo, :80 the read in shown, :85-102 pseudo().
- L50 [wrong-value] The function has moved to lines 57-63.
  - quote: ``ui(id, count, text, other)` (`words.rs:51-57`)`
  - evidence: crates/wording/src/words.rs:57 `pub fn ui(id: &str, count: f64, text: &str, other: &str)`.
- L51 [wrong-value] `Message` is now in crates/wording/src/message.rs. It has 158 table variants plus 3 added by hand (NoticeTitle, NoticeBody, SourceLabel), with the macro at :64-143 and the table at :145-811. The `Line` enum and cli.rs no longer exist.
  - quote: `The Rust `Message` enum has about 101 variants (`crates/client/src/text/message.rs:58-113` macro, `115-255` variants), each mapped to a Fluent id and to named arguments (`message.rs:85-93`). The CLI's `Line` enum has 39 variants at HEAD and 41 in the working tree (`crates/client/src/text/cli.rs:19-22`)`
  - evidence: `grep -c '=> "msg-' crates/wording/src/message.rs` gives 158; message.rs:64 macro_rules! messages, :145 messages! {; crates/client/src/text/cli.rs is absent (dce78ba0).
- L52 [renamed-or-moved] The table is now the `kinds!` macro (notice.rs:1363, invoked at :1411), and title_id and body_id are at :1395 and :1402. The ids have the `msg-` prefix (`msg-notice-<code>-title`, `msg-source-<code>`), and the wording is in crates/wording/src/notice.rs.
  - quote: `` Notice ids come from one `ids!` table in pg-model (`crates/model/src/notice.rs:798-848`; the `title_id` and `body_id` methods it generates start at `:782`) and are looked up as `notice-<code>-title`, `notice-<code>-body` and `source-<code>` (`crates/client/src/text/notice.rs:43-60`). ``
  - evidence: crates/model/src/notice.rs:1363 `macro_rules! kinds`, :1411 `kinds! {`, :1395 title_id; notice.rs:22 and :29 name `msg-notice-<code>-title` and `msg-source-<code>`; text.ftl has 69 `^msg-notice-.*-title` entries.
- L53 [wrong-value] The enum is now at refusal.rs:77-78 (serde kebab-case) and its keys are at :160-169. The wording function is `pg_wording::refused_reason` at crates/wording/src/message.rs:819-828.
  - quote: ``RefusedReason` codes are kebab-case (`crates/model/src/refusal.rs:58-84`), and their words come from the seam (`crates/client/src/text/message.rs:262-270`).`
  - evidence: crates/model/src/refusal.rs:77 `#[serde(tag = "reason", rename_all = "kebab-case")]`, :78 `pub enum RefusedReason`; crates/wording/src/message.rs:819 `pub fn refused_reason`.
- L54 [renamed-or-moved] The parser has moved to crates/desktop-shared/src/command_line.rs:285-286, with the `--locale=fr` tests at about :643-698. The set_pseudo call is now at crates/desktop/src/lib.rs:187-188, as `pg_wording::set_pseudo`. The same references recur at lines 276, 281, 402 and 412.
  - quote: `Command-line `--locale` accepts only `pseudo`, and the parser rejects any other value (`crates/desktop/src/command_line.rs:271-273`, tests at `:646-700` treat `--locale=fr` as a bad option). `set_pseudo` is called once at startup (`crates/desktop/src/lib.rs:129-130`).`
  - evidence: crates/desktop-shared/src/command_line.rs:286 'is not a locale: pseudo is the only one'; :680 and :698 '--locale=fr'; crates/desktop/src/lib.rs:188 `pg_wording::set_pseudo(command_line::hooks().pseudo);`.
- L59 [wrong-value] After the desktop split there are 46 non-test QML files across five crates (desktop 2, desktop-shared 30, desktop-gallery 8, desktop-search 4, desktop-library 2), and 26 of them hold a `Words` instance. The facade is now crates/desktop-shared/src/words.rs with its bridge at bridges/words_bridge.rs. It also exposes `verdictSymbol`, `fixSymbol` and `count`.
  - quote: `34 QML files are in `crates/desktop/qml`; 18 of them hold a `Words` instance (`crates/desktop/src/words.rs:13-29`, `words_bridge.rs:23-39`). The facade exposes `text`, `phrase`, `rating_symbol` and `timecode`.`
  - evidence: `git ls-files '*.qml' | grep -v /tests/ | wc -l` gives 46; 26 files match 'Words *{'; crates/desktop-shared/src/words.rs:11-46 (rating_symbol, verdict_symbol, fix_symbol, timecode, count, text, phrase).
- L60 [wrong-value] The test is now in crates/desktop-shared/src/words.rs:191-237. It parses the QML with tree-sitter (qml_source), and it also collects the ids used from Rust and C++ and the hint ids. There are now 252 calls: 228 words.text and 24 words.phrase.
  - quote: `The desktop test scans the QML source for `words.text("...")` and `words.phrase("...")` and checks that the set equals the entries of `ui.ftl` (`crates/desktop/src/words.rs:39-79`). The count of such calls is 141 in one investigation and 119 in three others`
  - evidence: crates/desktop-shared/src/words.rs:192 `fn the_qml_words_and_the_ui_entries_are_the_same_set`; `grep -o -E 'words\.(text|phrase)\('` over the non-test QML gives 228 + 24.
- L61 [renamed-or-moved] The file has moved. The struct is still empty.
  - quote: ``WordsRust` is an empty struct (`crates/desktop/src/words/state.rs:1-9`)`
  - evidence: crates/desktop-shared/src/bridges/words_state.rs:5 `pub struct WordsRust;`
- L62 [wrong-value] The list is out of date. The log level letters are now entries (`ui-log-level-*`, LogPanel.qml:38). The filter joins are `label + " · " + words.count(count)` (FilterBar.qml:222, 261, 299, 439). The HUD join is ' · ' at Hud.qml:239. The error line is at InboxPanel.qml:368, the inbox count is `"×" + words.count(row.count)` at InboxPanel.qml:241, and the toast mark is '⚠️' at StatusBar.qml:106. The files have moved to desktop-gallery, desktop-search, desktop-library and desktop-shared.
  - quote: `About 12 user-visible sentences are assembled from literal fragments in QML: the HUD info line and its `   ` separators (`Hud.qml:58, 89-96`), the HUD counter `(index+1) / count` (`Hud.qml`), the filter count's literal arrow (`TopBar.qml:101`), a file's error line (`reason + ": " + error`, `InboxPanel.qml:437`), a group title ... (`YandexPanel.qml:77`), the inbox count `"×" + row.count`, the log level letters `E`, `W`, `I` (`LogPanel.qml:121`), the toast's `⚠` prefix (`StatusBar.qml:79`), and two spaces between a filter label and its count (`FilterBar.qml:148, 173, 240`).`
  - evidence: crates/desktop-library/qml/LogPanel.qml:38 levelWords from words.text("ui-log-level-*"); crates/desktop-search/qml/FilterBar.qml:222; crates/desktop-gallery/qml/Hud.qml:239; crates/desktop-shared/qml/InboxPanel.qml:241, 368; StatusBar.qml:106.
- L63 [renamed-or-moved] The rating symbols are now `pg_wording::RATING_SYMBOLS` (crates/wording/src/lib.rs:44): emoji ☆ ❌ ❔ 🔨 ✔️ ⭐. There are also new `VERDICT_SYMBOLS` (:47) and `FIX_SYMBOL` (:50). The symbol glyph sites listed in this bullet are in the split crates and are drawn in Theme.symbolFamily and Theme.emojiFamily.
  - quote: `Rating symbols are Rust constants (`crates/client/src/text.rs:29`), which are not in Fluent and are not touched by the pseudo-locale.`
  - evidence: crates/wording/src/lib.rs:44 `pub const RATING_SYMBOLS: [&str; 6] = ["☆", "❌", "❔", "🔨", "✔️", "⭐"];`
- L64 [wrong-value] `Hint` is now at keys.rs:342 with 23 variants (`Hint::ALL: [Hint; 23]` at :393). Each variant has a key id and most have a label id: 45 `ui-hint-*` entries in crates/wording/locales/en/ui.ftl. The join is `pg_wording::hint` (crates/wording/src/lib.rs:492-500) and `hint_chips` (:505). The separator is at ui.ftl:275, and keymap is crates/desktop-shared/src/keymap.rs:166-192.
  - quote: `the `Hint` enum (`crates/client/src/keys.rs:204-230`) names 22 `ui-hint-*` entries of `crates/client/locales/en/ui.ftl`, and `text::hint` (`crates/client/src/text.rs:315-323` ...) joins the words with the entry `ui-hint-separator` (`ui.ftl:182`). They reach `desktop/src/keymap.rs:152-162`, `keymap_bridge.rs:33-37`, `Hud.qml:68` and `Main.qml:408`.`
  - evidence: crates/client/src/keys.rs:342 `pub enum Hint`, :393 `ALL: [Hint; 23]`, :421 key_id; `grep -c '^ui-hint-' ui.ftl` gives 45; ui.ftl:275 `ui-hint-separator`.
- L65 [wrong-value] The lines have moved: Day::parse is at date.rs:68-76, the input check at input.rs:134, and the placeholder at crates/desktop-search/qml/FilterBar.qml:128. These refs recur at lines 73 and 315.
  - quote: `(`crates/model/src/date.rs:64-70`, `crates/client/src/input.rs:99-112`), and the placeholder is `FilterBar.qml:90`.`
  - evidence: crates/model/src/date.rs:68 `pub fn parse`, :71 the shape match; crates/client/src/input.rs:134 `Field::Day(_) => Day::parse(text).is_some()`; FilterBar.qml:128 placeholderText ui-date-format.
- L66 [renamed-or-moved] The guard has moved to crates/desktop-shared/src/qml_text.rs. Its textFormat test is at :65-79, and it also checks colour literals. The `qml_text.rs` line 91 reference recurs at line 408.
  - quote: `The QML text guard (`crates/desktop/src/qml_text.rs:91`) checks that labels set `textFormat`.`
  - evidence: crates/desktop-shared/src/qml_text.rs:66 `fn every_label_that_shows_a_value_is_plain_text`, :104 `no_colour_literal_outside_theme`.
- L70 [wrong-value] No `Qt.locale()` call remains in the QML. Counts now go through `words.count` (pg_wording::group_digits, fixed comma), and a test forbids raw numbers in phrases. The one `Qt.formatDateTime` is at crates/desktop-shared/qml/InboxPanel.qml:253. The same counts recur at lines 207, 311 and 315.
  - quote: `Seven QML sites format numbers or dates with the process default locale: seven `Qt.locale()` calls on six lines (`TopBar.qml:85-86`, `GalleryGrid.qml:151-152`, `FolderTree.qml:63`, `FilterBar.qml:62`), and one `Qt.formatDateTime` with the fixed pattern `yyyy-MM-dd hh:mm` (`InboxPanel.qml:326``
  - evidence: grep for 'Qt.locale' over the non-test QML: no match; crates/desktop-shared/src/bridges/words_bridge.rs `count` ('the one formatter every count on screen goes through'); crates/desktop-shared/src/words.rs:242 a_number_reaches_a_phrase_through_words_count; InboxPanel.qml:253.
- L71 [wrong-behavior] group_digits is now at crates/wording/src/lib.rs:390-400 and the MB/KB formats are at :296-298. The CLI is gone. Qt no longer formats counts, so the claimed mix of `1 234` and `1,234` in one window no longer happens.
  - quote: `Rust groups counts with a fixed comma (`crates/client/src/text.rs:247-251`, `group_digits` around `:264-279`), formats the info line's MB and KB with `{:.1}` and `{:.0}` (`text.rs:220-222`), and uses a fixed point in the CLI (`crates/cli/src/lib.rs:95-96, 411` and `report.rs:107-109`). The pieces of one window can therefore show `1 234` from Qt and `1,234` from Rust.`
  - evidence: crates/wording/src/lib.rs:390 `pub fn group_digits`, :296-298; crates/cli removed in dce78ba0; no Qt.locale() in the QML.
- L72 [wrong-value] The comments are now at crates/wording/src/message.rs:27 and words.rs:34, and text.rs is now crates/wording/src/lib.rs.
  - quote: ``message.rs:28` says a locale formats a range's end (`NUMBER()`), which is false for this version; `words.rs:37` names `NUMBER()` and `DATETIME()` without that claim, and `text.rs:95-98``
  - evidence: crates/wording/src/message.rs:27 '/// A range's end: a Fluent number, which a locale formats (`NUMBER()`)'; words.rs:34.
- L78 [renamed-or-moved] The table DDL is now in crates/catalog/src/baseline.sql:125-140. It has `kind` and `data` columns and still no language column.
  - quote: `The catalog's `notices` table has no language column (`crates/catalog/src/schema.rs:76-91`).`
  - evidence: crates/catalog/src/baseline.sql:125 `CREATE TABLE notices(` ... :133 kind, :134 data.
- L79 [wrong-value] notice.rs is now 2,739 lines and has 35 `error: String` occurrences, so every line number in this bullet (398-402, 443-447, 207-214, 375-376, 224-229) is wrong. For example, CacheStartedOver is at :796-803, CatalogRebuilt at :715-719, RoundPanicked at :638 and Carried::Nothing at :338-341. The wording lines are now crates/wording/src/notice.rs. The CLI stderr prints (`crates/cli/src/report.rs`) no longer exist.
  - quote: `About 29 non-test `error: String` fields in pg-model's `notice.rs` (`crates/model/src/notice.rs:221-571`...)`
  - evidence: `git grep -c 'error: String' crates/model/src/notice.rs` gives 35; notice.rs:796 CacheStartedOver, :715 CatalogRebuilt; crates/cli removed in dce78ba0.
- L80 [missing-path] The DDL has moved to baseline.sql, and the `file_writes_checked` table no longer exists. The same five-table list recurs in 4.4 at line 219.
  - quote: ``file_failures.error` (`schema.rs:118`), `folder_failures.error` (`schema.rs:314`), `analysis.error` (`schema.rs:552`), `file_writes.error` (`schema.rs:670`) and `file_writes_checked.error` (`schema.rs:213`).`
  - evidence: crates/catalog/src/baseline.sql:150 file_failures.error, :206 folder_failures.error, :29 analysis.error, :179 file_writes.error; `grep file_writes_checked` over crates/catalog/src: no match.
- L82 [wrong-value] The schema has changed. `roots` has no path column (it references `folders`), so paths are `folders.path` and `folders.name` BLOBs. A file's name is `links.name` BLOB, not `files.name`. `views` now also has `folder` and `recursive`, and the INSERT is at views.rs:32. The same table list recurs in 4.4 at lines 220-221.
  - quote: `User data is stored exactly: `roots.path` as a BLOB (`schema.rs:640-644`), `files.name` as the OS name bytes (`schema.rs:511-512`), and `views.name` as typed text (`schema.rs:680-686`, written with `INSERT OR REPLACE` at `crates/catalog/src/browse/views.rs:26-29`).`
  - evidence: crates/catalog/src/baseline.sql:250-254 roots(id, folder_id, added); :314-320 folders name/path BLOB; :391-396 links.name BLOB; :112-118 views(name, folder, recursive, query, sort); crates/catalog/src/browse/views.rs:32.
- L83 [wrong-value] There are still eleven fields, but the struct is now at prefs.rs:22-57 and carries a `version` field (PREFS_VERSION). The PG_HOME/PG_PREFS resolution is described at config.rs:68-70 and layout.rs:22/40.
  - quote: `Prefs (`crates/app/src/prefs.rs:18-41`) hold eleven fields, none of them a language. The struct is `serde(default)` and ignores unknown fields (`prefs.rs:18-19, 98-110`; lines 1-2 are the module header), so a field can be added without a migration. The file is `gallery.json` under `PG_HOME` (`crates/app/src/config.rs:13-23`), or at the path `PG_PREFS` gives (`crates/library/src/layout.rs:38`).`
  - evidence: crates/app/src/prefs.rs:20-24 (doc, serde(default), struct), :28 `pub version: i64`; crates/app/src/config.rs:68; crates/library/src/layout.rs:22 PREFS_FILE, :40.
- L84 [wrong-value] The tokens are now formatted at crates/app/src/yandex.rs:245-246. The same lines are cited at line 337.
  - quote: `` Saved Yandex files are named `<photo stem> (yandex WxH)` or `<photo stem> (yandex similar N)` with English tokens (`crates/app/src/yandex.rs:309, 319, 334-340`). ``
  - evidence: crates/app/src/yandex.rs:245 `format!("yandex {width}x{height}")`, :246 `format!("yandex similar {n}")`.
- L85 [wrong-behavior] A rating write now also sets `EXIF:Rating`, `EXIF:RatingPercent` and `XMP-microsoft:RatingPercent` when the file already holds them. The line numbers have moved: write_rating is at :246-280, copy_tags at :283-297 and write_orientation at :301-306. The same tag pair is listed in 4.4 at line 225.
  - quote: `ExifTool writes two numeric tags only: `XMP:Rating` and `EXIF:Orientation` (`crates/exiftool/src/lib.rs:132, 175-176`). The copy path copies every tag the output can carry (`exiftool/src/lib.rs:158-170`)`
  - evidence: crates/exiftool/src/lib.rs:255-265 (tags vec with -XMP:Rating, -EXIF:Rating, -EXIF:RatingPercent, -XMP-microsoft:RatingPercent).
- L89 [wrong-value] The line numbers have moved.
  - quote: `and "PhotoGallery" (the data folder `%LOCALAPPDATA%\PhotoGallery`, `crates/README.md:242`, and `crates/platform/src/dirs.rs:1, 32`)`
  - evidence: crates/README.md:316; crates/platform/src/dirs.rs:1 and :37.
- L90 [wrong-behavior] The error box now takes its title from the seam: `pg_wording::ui("ui-app-name", ...)` in crates/desktop-core/src/alert.rs:6, since 01951d60. fatal() is at crates/desktop/src/lib.rs:367-376, init errors at :180-181 and Config::from_env at :193-196. The dirs.rs errors are at :37-38 and :46. The same 'caption' item recurs at lines 186 and 305.
  - quote: `Error box: `crates/desktop/src/alert.rs:5-6` titles it with the literal `"Photo Gallery"`, not through the seam. `fatal()` shows its text (`crates/desktop/src/lib.rs:236-239`).`
  - evidence: crates/desktop-core/src/alert.rs:6 `pg_platform::message::error_box(&pg_wording::ui("ui-app-name", 0.0, "", ""), message);`; git log -S '"ui-app-name"' gives 01951d60.
- L91 [renamed-or-moved] The hook is now crates/desktop-core/src/panic_log.rs:45, and it calls `pg_wording::internal_error` (crates/wording/src/lib.rs:620-626). The same refs recur at line 345.
  - quote: `Crash box: the panic hook (`crates/desktop/src/panic_log.rs:23-32`) calls `text::internal_error` (`crates/client/src/text.rs:443-449`)`
  - evidence: crates/desktop-core/src/panic_log.rs:45; crates/wording/src/lib.rs:620 `pub fn internal_error`.
- L92 [renamed-or-moved] The file is now crates/desktop-shared/src/command_line.rs, with the Display at :97 and the sites at about :274-439. The screenshot refusal is at crates/desktop/src/lib.rs:299-310. Bad options are logged through `tracing::warn!` (lib.rs:205). The same refs recur at lines 112, 185 and 305.
  - quote: `about 20 English refusal reasons in `crates/desktop/src/command_line.rs` (sites at `:94, 232-389`), printed as `{option}: {reason}; ignored` (`:94`) and as `screenshot: refused: ...` on stderr (`crates/desktop/src/lib.rs:226-232`).`
  - evidence: crates/desktop-shared/src/command_line.rs:97 `write!(f, "{}: {}; ignored", ...)`; :274-439 Err(...) sites; crates/desktop/src/lib.rs:308 'screenshot: refused: {bad}'.
- L93 [missing-path] The user-facing CLI no longer exists. crates/cli was removed in dce78ba0 ('Headless driver replaces the CLI'). `gallery` only opens the window, and the developer driver `pg-driver` is 'not shipped'. Lines 93-95 (help, value parsers, error chains) describe removed code, and so do the CLI rows in 4.2 (lines 188-191).
  - quote: `CLI: the help is clap's derive output. The `about` string is `crates/cli/src/args.rs:13`, and 38 doc-comment lines on `Cli`, `PipelineArgs` and `Command` are at `args.rs:15-125`.`
  - evidence: crates/gallery/src/main.rs:1-2 ('The library's command line is gone; its developer uses are `pg-driver`'); crates/driver/src/lib.rs:3 ('it is not shipped'); `git ls-files crates/cli` is empty.
- L96 [wrong-value] The log header is now written by `pg_log::pipeline::install` at crates/desktop/src/lib.rs:162. The Justfile citation (:57) is also stale: the deploy recipe is at :74.
  - quote: `The app's version appears only in the log header (`crates/desktop/src/lib.rs:142-145`).`
  - evidence: crates/desktop/src/lib.rs:162 `pg_log::pipeline::install(&format!("gallery {}", env!("CARGO_PKG_VERSION")), ...)`.
- L98 [wrong-value] The README alt text is now on line 3.
  - quote: `The mascots carry no words; the English alternative texts are `README.md:4` and `site/index.html:20`.`
  - evidence: README.md:3 `<img src="crates/desktop-shared/resources/app-icon.png" alt="The app icon: mascot 03, ...`
- L99 [wrong-value] site/index.html is now 5,515 bytes. The figure was pinned to an old HEAD but reads as current.
  - quote: `9,593 bytes at HEAD`
  - evidence: `wc -c site/index.html` gives 5515.
- L103 [wrong-behavior] The crates now log through `tracing` (about 318 `tracing::{info,warn,error,debug}!` calls), and pg-log is the subscriber pipeline. No `pg_log::info/warn/error` macro calls remain. The log crate's docs now describe the pipeline, not 'every notice the inbox shows'. trace.rs and screenshot.rs have moved to crates/desktop-shared/src. The same pg_log count recurs in 4.5 at line 231 ('about 51').
  - quote: `Logs are English and have no word layer: 67 `pg_log` call lines as of 2026-11-21 (3 info, 57 warn, 6 error, 1 panic; a grep of `crates/`, outside tests), the log header (`crates/desktop/src/lib.rs:144`), a warning at `lib.rs:158`, the trace stage at `crates/desktop/src/trace.rs:26`, and the screenshot harness's report (`crates/desktop/src/screenshot.rs:32-52, 96-114`). The `log` crate's documentation says it holds diagnostics and every notice the inbox shows, recorded by its code (`crates/log/src/lib.rs:1-8`).`
  - evidence: `git grep -c -E 'pg_log::(info|warn|error|panic)'` matches only crates/log/src/pipeline/panic.rs; crates/log/src/lib.rs:1-2 'the crates that do the work emit through `tracing` and `pg-span`, and this crate writes what they emit'.
- L105 [renamed-or-moved] The file has moved. The same reference recurs at lines 305 and 345.
  - quote: `Some log lines are read as user messages: `crates/desktop/src/controller.rs:42-46` logs `--apply-view=NAME: no saved view has that name` with the typed name.`
  - evidence: crates/desktop-shared/src/controller.rs:49 `tracing::warn!("--apply-view={name}: no saved view has that name; ignored");`
- L106 [wrong-value] The lines have moved, and the failures are no longer `bail!`: they are `Error::failed(format!(...stderr...))`. The charset is at :198 and :334, the stdout parse at :292 (updated/unchanged) and :493 (created), and the failures at :276-277, :294-295 and :307-308. The same lines are cited at line 347.
  - quote: `(`crates/exiftool/src/lib.rs:107, 202` ...). Its stderr is inserted into English `bail!` messages (`exiftool/src/lib.rs:153, 170, 181` ...). Success is detected by parsing its English stdout: `updated`, `unchanged` and `1 image files created` (`exiftool/src/lib.rs:167, 262-263`).`
  - evidence: crates/exiftool/src/lib.rs:198, :334 (-charset filename=utf8); :292; :493 created(); :276 Error::failed(format!("ExifTool couldn't write the rating ... {}", stderr.trim())).
- L107 [wrong-value] The lines have moved. The same refs recur at line 349.
  - quote: `FFmpeg: decoder errors come from `av_strerror` at run time (`crates/video/src/ffi.rs:40-52`), and the app's own literals are also decoder errors: `no decoder for {codec}` (`ffi.rs:326`), `out of memory` (`ffi.rs:123`), `av_packet_alloc failed` (`crates/video/src/ffi.rs:288`) and `no picture size` (`crates/video/src/lib.rs:122`).`
  - evidence: crates/video/src/ffi.rs:64-66 av_strerror; :403 'no decoder for'; :130, 144, 150 'out of memory'; :365 'av_packet_alloc failed'; crates/video/src/lib.rs:40 `const NO_PICTURE_SIZE`.
- L108 [status-stale] The Yandex `Unexpected` details are now typed: `YandexError::Unexpected(pg_model::yandex::UnexpectedReason)` (types.rs:24). Each reason has its own Message, worded at crates/wording/src/lib.rs:540-550. This is the phase 5 / RS-08 item, done in 22940ebc. `desktop/src/yandex.rs:371` is now crates/desktop-search/src/yandex.rs:657 and :665. The same item recurs at lines 196, 335, 351 and 435.
  - quote: `and 9 English literals in `YandexError::Unexpected` details (`crates/yandex/src/parse.rs:10, 11, 15, 108, 110, 138, 141`, `fetch.rs:44, 53`), which `types.rs:30` maps to `RequestError::Unexpected(detail)`. ... The seam renders `unexpected Yandex response: {detail}` (`crates/client/src/text.rs:372-381`), and the test pins `no cbir_id` (`text.rs:715-717`).`
  - evidence: crates/yandex/src/types.rs:24; crates/yandex/src/parse.rs:12-17, 110-134 (UnexpectedReason::*); crates/wording/src/lib.rs:540-550; `git log -S UnexpectedReason` gives 22940ebc (2026-11-21).
- L117 [contradiction] This bullet (correctly) says the Save and Cancel buttons are Words entries. The doc contradicts it elsewhere: 4.2 line 194 lists 'Qt standard buttons 2 (Save, Cancel) SaveViewDialog.qml:38', 5.7 line 357 says 'The only Qt-owned text is the Save and Cancel buttons of SaveViewDialog.qml:38', and phase 1 line 431 still lists 'Replace the two Qt buttons with Words entries'.
  - quote: `No dialog uses Qt's standard buttons: `SaveViewDialog.qml` now has Words-labelled buttons (`ui-save`, `ui-cancel`), as the other dialogs do.`
  - evidence: crates/desktop-shared/qml/SaveViewDialog.qml:38-47: a DialogButtonBox with Buttons whose text is words.text("ui-save") and words.text("ui-cancel"); no standardButtons anywhere in the QML.
- L118 [wrong-value] The picker code is now crates/platform/src/picker.rs:1 (doc) and :85-112 (pick_with, pick), plus crates/desktop-shared/src/picker.rs. The same refs recur at lines 305 and 359.
  - quote: `The Windows folder picker is the system `IFileOpenDialog` (`crates/platform/src/picker.rs:132, 177-183`, `crates/desktop/src/picker.rs:2-3`)`
  - evidence: crates/platform/src/picker.rs:1 '`IFileOpenDialog`', :105 `pub fn pick`; crates/desktop-shared/src/picker.rs:77-78 native_dialog / NATIVE.
- L119 [wrong-value] The flag is now at Justfile:74. The same ':57' ref recurs at lines 357 and 422.
  - quote: `The Justfile's deploy recipe passes `--no-translations` (`Justfile:51-57`; `:57` per another investigator)`
  - evidence: Justfile:74 windeployqt ... --no-translations.
- L120 [wrong-value] One `layoutDirection: Qt.RightToLeft` now exists, on a row in crates/desktop-gallery/qml/Hud.qml:108. It is a row order, not mirroring. The QML files cited have moved to the split crates, so the line numbers are stale. 4.3 line 209 ('0' uses) has the same error.
  - quote: `Mirroring: no `LayoutMirroring`, `layoutDirection` or `RightToLeft` setting exists in `crates/desktop` (the grep is clean across `qml`, `src` and `cpp`). Anchors are left-based (`Main.qml:515`). Hard-coded x positions: `GalleryGrid.qml:136` ..., `FolderTree.qml:43, 47``
  - evidence: crates/desktop-gallery/qml/Hud.qml:108 `layoutDirection: Qt.RightToLeft`.
- L121 [wrong-behavior] Panel::Step is in crates/client/src/keys.rs:303 and :317-318. The hint glyphs are no longer Rust constants: every hint key is a `ui-hint-*-key` entry (keys.rs:421-441).
  - quote: `Key semantics are not mirrored: the left and right keys mean back and forward (`Panel::Step`, `keymap_bridge.rs:44-46`), and the hint glyphs `← → step` and `↑ 4`, `↓ 1` are Rust constants (`keys.rs:205-226`).`
  - evidence: crates/client/src/keys.rs:317 `Key::Left => Panel::Step { forward: false }`; :421-441 key_id returns 'ui-hint-*-key' ids.
- L122 [renamed-or-moved] Notice isolation is now in crates/wording/src/notice.rs (:5 and `isolated`), and the volume notes are isolated too (lib.rs:643). The text.rs and desktop notices.rs line refs point at removed files, so whether the info line and scan root are isolated has to be re-checked. The same ref recurs at line 319.
  - quote: `Paths in notices are isolated by hand with U+2068 and U+2069 (`crates/client/src/text/notice.rs:1-33, 104-138`). Other path values are not isolated: the info line's path, the scan line's root, the filter's name needle and the failed-file line (`text.rs:150-151, 225, 230-233, 322-325` at HEAD; ... `crates/desktop/src/notices.rs:125`).`
  - evidence: crates/wording/src/notice.rs:5 'A path is set bidi-isolated ([`isolated`])'; crates/wording/src/lib.rs:643 volume_note isolated.
- L123 [wrong-behavior] Theme.qml now defines `symbolFamily` (Segoe UI Symbol) and `emojiFamily` (Segoe UI Emoji) at :22-23, and many symbol and emoji texts set `font.family` to them (GridCell, Hud, RatingBar, RatingPopup, FilterBar, FolderTree, ResultTile, YandexPreview). The monospace family is at desktop-library/qml/LogPanel.qml:404. 23 of the 46 QML files import Fusion. The offscreen font folder is set in crates/desktop-shared/cpp/gui_app.cpp:46-57. 4.3 line 210 ('1 (`monospace`)') has the same error. See docs/plans/FONT_FALLBACK_PLAN.md.
  - quote: `Fonts: the only `font.family` is `monospace` for log times (`LogPanel.qml:119`). There is no font in `Theme.qml` (colours only) and no application font set by the app. ... 20 of the 34 QML files import `QtQuick.Controls.Fusion`. Offscreen test runs take their fonts from `%WINDIR%\Fonts` (`crates/desktop/cpp/gui_app.cpp:17-29`)`
  - evidence: crates/desktop-shared/qml/Theme.qml:10-23; grep 'font.family' over the QML gives about 30 sites; `xargs grep -l 'import QtQuick.Controls.Fusion'` gives 23 files; gui_app.cpp:57 qputenv("QT_QPA_FONTDIR", windir + "/Fonts").
- L125 [wrong-value] Still true, but the lines have moved. The same Main.qml:17-18 ref recurs at line 410.
  - quote: `The window is 1600 by 1000 with no `minimumWidth` (`Main.qml:17-18`). Only the split view has a minimum width of 160 (`Main.qml:529`).`
  - evidence: crates/desktop/qml/Main.qml:21-22 width 1600 / height 1000; :675 SplitView.minimumWidth: 160.
- L129 [renamed-or-moved] The parse tests are now crates/wording/src/message.rs:873 (the_english_file_parses) and words.rs:110 (the_ui_file_parses_and_names_each_id_once, which also checks the `msg-` and `ui-` prefixes). The CLI tests are gone with cli.rs. The id-set test is crates/desktop-shared/src/words.rs:191-237. The same refs recur at line 385.
  - quote: `Fluent resources are parsed by tests for each file (`crates/client/src/text/message.rs:308`, `words.rs:107`, `cli.rs:450`). ... Every CLI line has no `{` left (`cli.rs` `every_line_is_worded_by_its_entry_with_its_values` (planned)). The desktop's QML and `ui.ftl` id sets are equal (`crates/desktop/src/words.rs:70-78`).`
  - evidence: crates/wording/src/message.rs:843-875 tests; crates/wording/src/words.rs:110-120; crates/desktop-shared/src/words.rs:192.
- L130 [renamed-or-moved] The pseudo test is at words.rs:131-138, and the integration test has moved to crates/wording/tests.
  - quote: `The pseudo-locale is tested for accents and padding (`words.rs:126-133`) and by `crates/client/tests/describe_pseudo.rs:9-40`.`
  - evidence: crates/wording/src/words.rs:131 `fn the_pseudo_locale_accents_letters_and_keeps_digits`; crates/wording/tests/describe_pseudo.rs.
- L131 [renamed-or-moved] text.rs is now crates/wording/src/lib.rs (tests from :628), cli.rs is gone, and command_line.rs is in desktop-shared. The desktop lib.rs refusal test is at about :378-396. The same list recurs at line 412.
  - quote: `Many value tests pin English output: `text.rs:496-801`, `cli.rs:462-482`, `keys.rs:317-354`, `crates/desktop/src/lib.rs:249-260`, and `command_line.rs:646-700`.`
  - evidence: crates/wording/src/lib.rs:628 `mod tests`; crates/desktop/src/lib.rs:378 `mod refusal_tests`, :394-395 pinned lines.
- L133 [wrong-value] The wasm32 check is at lint.py:45 and covers only pg-model and pg-client, not the seam's pg-wording. boundaries.py runs at :90-92. The step list now also has feature clippies, fuzz fmt and clippy, `uv lock --check` and `npm ci --dry-run`. The deny recipe is at Justfile:180. The QML lint recipe is `lint-qml` (Justfile:286), which `lint` chains at :172. CI also runs `just test-qt` and `just test-eval`.
  - quote: ``just lint` runs `tools/lint.py`, whose steps are cargo fmt, clippy, cargo check for wasm32 (`lint.py:21`), cargo metadata, cargo doc, cargo machete, ruff, markdownlint, `boundaries.py` (`lint.py:56`); `cargo deny` is its own recipe (`just deny`, `Justfile:138`) that CI runs as a separate step; `lint_qml` is a separate recipe that runs after `lint` (`Justfile:223`).`
  - evidence: tools/lint.py:45, :90-92; Justfile:172 `lint: _qt _lint-tools && lint-qml`, :180 `deny:`, :286 `lint-qml:`; .github/workflows/ci.yml:219, 229.
- L134 [wrong-value] There are now 26 compared scenarios (adding 'lanes') at :106-135, and three uncompared pseudo scenarios (pseudo-locale, pseudo-library, pseudo-lanes) at :136-143. The docstring says 'It was compare-shots.ps1', which is a history note, not a reference. The '25' and '2 pseudo' counts recur at lines 246, 408, 410, 431 and 432.
  - quote: `The screenshot matrix (`tools/compare_shots.py`, 25 scenarios at `:104-129`) compares pixels against a recorded reference. The two pseudo scenarios run but are not compared (`:131-136`, `:573-576`). Its docstring names `compare-shots.ps1`, which no longer exists`
  - evidence: tools/compare_shots.py:106-135 SCENARIOS (26 keys), :138-143 PSEUDO (3 keys), :4 'It was compare-shots.ps1.'
- L135 [renamed-or-moved] pg-client has no clippy.toml now (it is `no_std`). The ban list is crates/wording/clippy.toml, the only crate-level clippy.toml. The same claim recurs at lines 272 and 394.
  - quote: ``crates/client/clippy.toml` bans std file reads and writes, directory listing, the clock types and thread spawning (per the investigation).`
  - evidence: `ls crates/client/clippy.toml` fails; crates/wording/clippy.toml disallowed-methods std::fs::read/read_to_string/write/read_dir, std::thread::spawn, SystemTime::now.
- L141 [wrong-value] The counts are now 158 table messages, no CLI lines and 69 notice kinds (68 stored plus Unknown). The seam's wasm32 claim (tools/lint.py:21) is also wrong: pg-wording isn't in the wasm32 check.
  - quote: `Most of the app's user text is built in Rust (about 101 messages, 39 CLI lines and 47 notice kinds)`
  - evidence: message.rs has 158 '=> "msg-' rows; crates/model/src/notice/kinds.golden has 69 kind rows; golden.jsonl has 68 lines; tools/lint.py:45.
- L151 [wrong-value] The QML is now spread over five crates and has 252 calls (228 words.text, 24 words.phrase). The '141' and '18 files' figures recur in 4.3 at lines 204-206.
  - quote: `Resolved: a grep -o over crates/desktop/qml gives 141 (125 words.text, 16 words.phrase).`
  - evidence: grep -o over the non-test *.qml gives 228 words.text( and 24 words.phrase(.
- L152 [wrong-value] There are now 69 kinds in the `kinds!` table, including Unknown, and golden.jsonl has 68 lines. The '47 kinds' figure recurs at lines 178 and 247.
  - quote: `Resolved: the 47th is `Notice::Unknown`, which is never written (test `an_unknown_kind_is_not_written`; golden.jsonl has 46 lines). 46 kinds are stored.`
  - evidence: crates/model/src/notice/kinds.golden has 69 kind rows (71 lines with the header); `wc -l golden.jsonl` gives 68; text.ftl has 69 msg-notice-*-title entries; the test is at notice.rs:2210.
- L153 [wrong-value] The lines have moved to 11, 73, 87 and 155. The conclusion still holds.
  - quote: ``grep Svelte` in `WEB_CLIENT.md` finds four lines (7, 70, 84, 152)`
  - evidence: grep -n -i svelte docs/webclient/WEB_CLIENT.md gives 11, 73, 87, 155.
- L154 [wrong-value] REFACTOR_PLAN at d28e2f72^ holds S-08 rows at lines 829-830. It already records the correction at :752 ('ui.ftl has 155 ui- entries, not 103') and the script name at :753. ui.ftl itself now has 268 entries in 347 lines. The 'Compare script name' row (line 159) has the same wrong :830 ref.
  - quote: `103 ids in the plan (`d28e2f72^:docs/temp/REFACTOR_PLAN.md:829`) ... 155 entries and 206 lines in the working tree`
  - evidence: `git show d28e2f72^:docs/temp/REFACTOR_PLAN.md | sed -n 752,753p` gives '- S-19.2: `ui.ftl` has 155 `ui-` entries, not 103.' and '- S-19.3: `tools/compare-shots.ps1` is `tools/compare_shots.py`.'; `wc -l ui.ftl` gives 347.
- L158 [wrong-value] There are no CLI lines now. The desktop's call is at crates/desktop/src/lib.rs:188. The same claim recurs at line 406.
  - quote: `Agreed. CLI lines are never pseudo-accented, because only the desktop calls `set_pseudo` (`lib.rs:130`).`
  - evidence: crates/desktop/src/lib.rs:188; crates/cli removed in dce78ba0.
- L164 [status-stale] NOTIFICATIONS_PLAN.md does not name `pg_app::Note`. The mention is in docs/reference/NOTIFICATIONS_DESIGN.md:183, as a description of the old state. REFACTOR_PLAN :829-830 holds S-08 rows, and the corrections are at :752-753. All relative links in README.md and docs/plans/PLAN.md resolve, and site/index.html has no relative doc links. The `keys.rs:204-230` and `ui.ftl:206` refs are also stale (keys.rs:342-460, ui.ftl:338).
  - quote: ``docs/plans/NOTIFICATIONS_PLAN.md:149` names a `pg_app::Note` that no longer exists (PE-05); ... `d28e2f72^:docs/temp/REFACTOR_PLAN.md:829-830` has the 103 count and the `.ps1` name; and `README.md`, `site/index.html` and `docs/plans/PLAN.md` link to documents that do not exist at HEAD (SF-10).`
  - evidence: `git grep pg_app::Note docs` matches only docs/reference/NOTIFICATIONS_DESIGN.md:183 and this file; a link check of README.md and docs/plans/PLAN.md finds no missing targets; crates/wording/locales/en/ui.ftl:338 ui-selection-line.
- L174 [wrong-value] The 4.1 table is out of date. text.ftl is now crates/wording/locales/en/text.ftl with 310 entries and 39 selects. ui.ftl has 268 entries and 6 selects. cli.ftl no longer exists.
  - quote: `| `crates/client/locales/en/text.ftl` | 209     | 27            | `Message` variants through `message.rs`     |`
  - evidence: `grep -c '^[a-z][a-z0-9-]* *='` gives 310 and 268; `grep -c -- '->$'` gives 39 and 6; cli.ftl is absent.
- L184 [status-stale] The hint constants are gone (they are `ui-hint-*` entries) and text.rs no longer exists. Other 4.2 rows cite removed code: the CLI rows at lines 188-191, the Desktop fatal and caption row at line 186 (the caption is now through the seam), and the Qt standard buttons row at line 194 (done).
  - quote: `| Client (seam joins)                   | 2 joins, 22 constants                                     | `keys.rs:205-249`, `text.rs:195`                                                                           |`
  - evidence: crates/client/src/keys.rs:421-441 key_id ids; crates/desktop-core/src/alert.rs:6; crates/cli removed; SaveViewDialog.qml:40, 46.
- L196 [status-stale] These are now typed `UnexpectedReason` variants, each with its own Message, so no literal remains.
  - quote: `| Yandex unexpected details             | 9 literals (non-test)                                     | `yandex/parse.rs`, `fetch.rs`, `types.rs:30`                                                               |`
  - evidence: crates/yandex/src/types.rs:24; crates/wording/src/lib.rs:540-550.
- L197 [wrong-value] The exiftool lines have moved, and the BMP bails moved from edit/src/rewrite/bmp.rs to crates/codec/src/rewrite/bmp.rs:14, 19 and 41. That path is also cited at line 305 and in Sources line 456.
  - quote: ``codec/animation.rs:36`, `edit/crop.rs:32-54`, `exiftool/lib.rs:83-85``
  - evidence: crates/codec/src/rewrite/bmp.rs:14, 19, 41 'damaged BMP'; crates/edit/src/rewrite is absent.
- L222 [contradiction] Prefs has 11 fields (3.4 line 83 says eleven), not 7.
  - quote: `| `gallery.json` (prefs)                                                                                             | 7 fields, no words                           | Gains a `language` field.                                      |`
  - evidence: crates/app/src/prefs.rs:28-56: version, write_back, yandex_folder, real_size, show_borders, row_height, last_file, dev_mode, detect_borders, detect_duplicates, thumb_cache.
- L233 [other] The count is roughly right, but 3.6 lists four distinct literals, and 'out of memory' now appears three times (ffi.rs:130, 144, 150). The 'about 6' is not reconciled with that.
  - quote: `| FFmpeg           | `av_strerror` text and about 6 app literals                            | Passthrough; the app literals become typed messages    |`
  - evidence: crates/video/src/ffi.rs:130, 144, 150, 365, 403; crates/video/src/lib.rs:40.
- L241 [wrong-value] There are no Line or CLI tests now, and only two files are parsed. The current Fluent tests are: the_english_file_parses, the_messages_and_the_english_entries_name_the_same_ids, every_message_is_worded_by_its_entry, an_unset_value_is_worded_as_unset (message.rs), the_ui_file_parses_and_names_each_id_once (words.rs), and the_qml_words_and_the_ui_entries_are_the_same_set and a_number_reaches_a_phrase_through_words_count (desktop-shared words.rs).
  - quote: `| Fluent-checking cargo tests               | 6 (parse of three files, id sets for Message and Line, ui id uniqueness and prefix, QML and ui id sets, every message worded, CLI no-brace check) |`
  - evidence: crates/wording/src/message.rs:843-875; crates/wording/src/words.rs:109-120; crates/desktop-shared/src/words.rs:191-254.
- L249 [other] Not re-checkable here. The crate version (intl_pluralrules 7.0.2) still matches Cargo.lock, so no change is flagged. This is noted only to account for the claim.
  - quote: `all 73 candidate languages checked are present`
  - evidence: Cargo.lock:1190-1191 intl_pluralrules 7.0.2.
- L256 [renamed-or-moved] `pg_client::text` no longer exists. The seam is `pg_wording`, a std crate, while pg-client is `no_std` and has no Fluent dependency. The `LOCALES` table location (words.rs) and the include paths in the code sample (lines 261-266, `../../locales/en/…`, with `cli.ftl`) also need updating: from crates/wording/src/words.rs the path is `../locales/en/…`, and there are two files.
  - quote: `The design adds a `Locale` value to `pg_client::text`.`
  - evidence: crates/client/src/lib.rs:3-5; crates/wording/src/words.rs:10, 13 (`include_str!("../locales/en/text.ftl")`).
- L276 [missing-path] The CLI and crates/cli/src/args.rs no longer exist, so the CLI half of step 1 has nothing to apply to. The desktop parser is at crates/desktop-shared/src/command_line.rs:285-286.
  - quote: `` An explicit `--locale=<tag>` on the desktop and the CLI. ... The CLI has no locale option and no `set_pseudo` call today (its flags are in `crates/cli/src/args.rs`). It resolves its folders through `cli.layout()` (`args.rs:25-26`) but never reads `gallery.json`, so the CLI needs its own `--locale` ``
  - evidence: dce78ba0 removed crates/cli; crates/gallery/src/main.rs:1-2.
- L281 [wrong-behavior] There is no `pg_log::init`. The log pipeline is installed at crates/desktop/src/lib.rs:162, before set_pseudo (:188) and before Config::from_env (:193-196), and it buffers records until its file is attached. app::open is crates/desktop-core/src/app.rs:27 (pg_app's App::open is app.rs:126), called at lib.rs:221. The data-folder error is at lib.rs:195.
  - quote: `the saved `language` is in `gallery.json` under `config.layout.prefs()`, `Config::from_env` resolves the folders only at `lib.rs:137-140`, and the prefs store is opened inside `app::open` (`crates/app/src/app.rs:78`, called at `lib.rs:164`). The chain is therefore resolved after `Config::from_env` and after `pg_log::init` (`lib.rs:142`, so the once-only fallback log line is kept)`
  - evidence: crates/desktop/src/lib.rs:162 pg_log::pipeline::install; :188 set_pseudo; :193 Config::from_env; :221 pg_desktop_core::app::open; crates/log/src/lib.rs:4-5 ('It holds the records until its run file can be made').
- L287 [wrong-value] The preference-scope row is now WEB_CLIENT.md:574 (the same ref recurs at line 371), and the settings bridge is crates/desktop-shared/src/settings.rs.
  - quote: `following the preference-scope row at `WEB_CLIENT.md:558` (decided 2026-11-14) ... The settings bridge (`crates/desktop/src/settings.rs`) already reads and writes prefs through `update`.`
  - evidence: docs/webclient/WEB_CLIENT.md:574 '| P1 Preference scope'; crates/desktop-shared/src/settings.rs exists, crates/desktop/src/settings.rs does not.
- L291 [renamed-or-moved] The paths are crates/wording/src/message.rs and notice.rs, and there is no `Line` or cli.rs. The macro is at :64-143, `id` at :102 and `args` at :112, refused_reason at :819-828, and the id test at :843-853. The same ':85-93' args ref recurs at line 389.
  - quote: `Every user-visible Rust string is a `Message` (`crates/client/src/text/message.rs`), a `Line` in the CLI (`cli.rs`), a notice (`pg_model::Notice`, worded by `crates/client/src/text/notice.rs`), or a `RefusedReason` word (`crates/client/src/text/message.rs:263-270`, `refused_reason`). Each has a Fluent id (`Message::id`, the `messages!` macro at `message.rs:58-113`) and named arguments (`Message::args`, `message.rs:85-93`). The id test at `message.rs:285-309``
  - evidence: crates/wording/src/message.rs:64, 102, 112, 819, 844.
- L293 [renamed-or-moved] The facade is crates/desktop-shared/src/words.rs:9-47 with its bridge at bridges/words_bridge.rs, and the test is at :191-237. The test now also scans `pg_wording::ui("` in Rust and `words.text("` in C++, and it names hint and volume ids that Rust passes through constants. So some ids do pass through variables now.
  - quote: `The facade is `crates/desktop/src/words.rs:13-35` and its bridge `words_bridge.rs:23-39`. The desktop test (`words.rs:39-79`) ... The test does not see dynamic ids, and it does not see ids that pass through a variable (none exist today).`
  - evidence: crates/desktop-shared/src/words.rs:89-102 ids_in_native; :195-214 hint ids and pg_wording constants.
- L295 [missing-path] There is no CLI, `Line`, cli.rs or cli.ftl. Rule 1 (line 299) also still lists 'one of the three files' and 'a `Line`'.
  - quote: `**The CLI.** A CLI line is a `Line` (`cli.rs:19-22`) worded from `cli.ftl`. Help text is not in the seam, and it stays English (decided 2026-11-14).`
  - evidence: dce78ba0; crates/wording/src has no cli.rs.
- L302 [renamed-or-moved] The constants are now crates/wording/src/lib.rs:44-50 (RATING_SYMBOLS, VERDICT_SYMBOLS, FIX_SYMBOL).
  - quote: `The rating glyphs are Rust constants (`text.rs:29`) and move to a symbol table if a locale differs.`
  - evidence: crates/wording/src/lib.rs:44, 47, 50.
- L305 [status-stale] Several moves are done or have nothing left to move. The CLI items are gone with the CLI (dups.rs, borders.rs, main.rs, lib.rs, args.rs). The caption already uses `ui-app-name` (desktop-core/src/alert.rs:6). The log letters are entries (`ui-log-level-*`). The keys hint items are committed, not 'in the working tree'.
  - quote: `Also needed: the CLI's `Debug` list (`crates/cli/src/dups.rs:56`, still a `Debug` format at HEAD, confirmed; it becomes a `Line` variant in phase 1)... The caption (`alert.rs:5-6`) uses `ui-app-name` through the seam. ... The CLI borders contexts (`borders.rs`) become `Line` variants. The CLI's `main.rs:31, 50` and `lib.rs:146, 167, 301, 344` become `Line` variants. The value-parser messages (`args.rs:137-147`) become clap value-parser errors built from words. ... The `E`, `W`, `I` log letters become entries.`
  - evidence: crates/desktop-core/src/alert.rs:6; crates/desktop-library/qml/LogPanel.qml:38; crates/cli removed in dce78ba0; crates/gallery/src/main.rs has no error prints.
- L309 [wrong-value] The files have moved and grown (ui.ftl has 6 selects and text.ftl 39), so these line refs no longer point at the cited selects.
  - quote: `The English files use only `one` and `other` (`ui.ftl:165-167`, `text.ftl:80-86`).`
  - evidence: `grep -c -- '->$'` gives text.ftl 39 and ui.ftl 6; crates/wording/locales/en/*.ftl.
- L311 [status-stale] There is now a single count formatter: `pg_wording::group_digits` (crates/wording/src/lib.rs:390-400), which the QML reaches through `words.count` ('the one formatter every count on screen goes through'), and no `Qt.locale()` call remains. It is in pg-wording, not pg-client, and it is English-only (fixed comma). The CLI `{:.2}` no longer exists. The info line's formats are at lib.rs:296-298.
  - quote: `There is no single formatter. QML uses the OS locale through `Qt.locale()` (seven calls on six lines), Rust uses fixed separators (3.3), and Fluent's `NUMBER()` does not localise in 0.16. The proposal is one formatter in `pg-client`, `Numbers`... Both sides then use the formatter: `group_digits` (`text.rs:264-279`), the info line (`text.rs:218-223`), the CLI's `{:.2}` (`cli/lib.rs:95-96`), and the QML sites`
  - evidence: crates/desktop-shared/src/bridges/words_bridge.rs count doc; crates/desktop-shared/src/words.rs:33-35; crates/wording/src/lib.rs:390-400; no Qt.locale in the QML.
- L317 [renamed-or-moved] text.rs is now crates/wording/src/lib.rs, with `hint` at :492-500 and borders_info at :254. ui-selection-line is at ui.ftl:338, and notices.rs is now crates/desktop-library/src/notices.rs. These are committed, not 'in the working tree'.
  - quote: `the borders join (`text.rs:195`), and the hint and selection lines, which are entries already in the working tree (`text::hint` at `text.rs:315-318` joins `ui-hint-*` entries with `ui-hint-separator`; the selection line is `ui-selection-line` at `ui.ftl:206`...). ... as `notices.rs:124-136` already does.`
  - evidence: crates/wording/src/lib.rs:254, 492; crates/wording/locales/en/ui.ftl:338.
- L323 [renamed-or-moved] The words.rs lines have moved (15-18, 21-26). The model and notices files are now crates/desktop-gallery/src/gallery/model.rs and crates/desktop-library/src/notices.rs. There is no CLI thread.
  - quote: `The bundle is `thread_local!` (`words.rs:18-21`) ... the pseudo flag is a process-wide atomic (`words.rs:23-28`). ... (the gallery's selection text at `crates/desktop/src/gallery/model.rs:305-313`, the toast's words set at `crates/desktop/src/notices.rs:297-300`). Threads that word lines are ... and the CLI's main thread.`
  - evidence: crates/wording/src/words.rs:15-26; git ls-files crates/desktop-gallery/src/gallery/model.rs crates/desktop-library/src/notices.rs.
- L327 [renamed-or-moved] The files have moved.
  - quote: `(the shell's `qproperty` pattern at `crates/desktop/src/shell_bridge.rs:20-36`, and the change pump in `crates/desktop/src/pump.rs`)`
  - evidence: crates/desktop/src/bridges/shell_bridge.rs:25-31 qproperty; crates/desktop-core/src/pump.rs.
- L333 [wrong-value] The codes are in the `kinds!` table (notice.rs:1411 onward, with codes such as `RoundPanicked {} => "round-panicked"` at :1442). keymap.rs is in desktop-shared. There is no picker/state.rs (the picker state is bridges/picker_state.rs). The CLI flags and the CLI's CSV header no longer exist (borders output is crates/driver/src/borders.rs).
  - quote: `These are notice kind codes (`notice.rs:784-842`, with the golden lines in `crates/model/src/notice/golden.jsonl`) ... QML action codes (`keymap.rs:1-8`), picker purposes (`picker/state.rs:8-27`), log targets (the source code, `inbox.rs:970`), CLI flags, the CLI's CSV header and status values (`borders.rs:96-130`)`
  - evidence: crates/model/src/notice.rs:1411, 1442; crates/desktop-shared/src/keymap.rs; crates/desktop-shared/src/bridges/picker_state.rs; crates/driver/src/borders.rs.
- L335 [status-stale] The notice lines have moved (CacheStartedOver at :796-803 with its 'for the log' doc comment at :797-802, CacheDisabled at :805-808). The CLI stderr surface no longer exists. The scanner's busy state is now typed (`ScanError::Busy { root, holder }`, crates/scan/src/error.rs:77-81, from `pg_catalog::Error::ScanBusy`), although its Display at :157-158 is still English. The `Damage` Display is at judge.rs:45-53. The Yandex details are already typed (see line 108).
  - quote: ``CacheStartedOver.detail` (`notice.rs:444-448`) and `CacheDisabled.error` (`notice.rs:450-452`, from `app.rs:74`), which carry `pg_dbfile`'s `Damage` display (`judge.rs:46-53`) ... The CLI prints `CacheStartedOver.detail` on its stderr (`crates/cli/src/report.rs:36-41`), and the user runs the CLI, so that stderr is a user surface (decided 2026-11-14). The doc comment at `crates/model/src/notice.rs:443-447` ... the scanner's `Display` becomes a typed `ScanBusy { root, holder }` (RS-13).`
  - evidence: crates/model/src/notice.rs:796-808; crates/scan/src/error.rs:77, 157; crates/dbfile/src/judge.rs:45; crates/cli removed.
- L339 [missing-path] There is no NOTIFICATIONS.md at HEAD. The 'Adding a kind' checklist is in the notice module docs, and its step 3 names `msg-notice-<code>-title`, `-body` and `msg-source-<code>`. The entries this sentence names (`notice-<code>-title`, `source-<code>`) also lack the `msg-` prefix.
  - quote: `as `NOTIFICATIONS.md` already says ("Adding a kind", steps 1 to 4, SF-20).`
  - evidence: crates/model/src/notice.rs:52-62 '### Adding a kind' steps 1-4, :60 msg-notice ids; `git ls-files | grep NOTIFICATIONS.md` gives none.
- L351 [wrong-value] The lines have moved.
  - quote: `No request sends a language (the only header is User-Agent, `yandex/src/client.rs:50, 94`, `fetch.rs:36`)`
  - evidence: crates/yandex/src/client.rs:54, 102 `.header("User-Agent", USER_AGENT)`; fetch.rs:14 imports USER_AGENT.
- L361 [wrong-behavior] Theme.qml sets Segoe UI Symbol and Segoe UI Emoji families for the symbol and emoji texts (FONT_FALLBACK_PLAN). No font file is shipped (no .ttf, .otf or .woff in git), so only the second half of the sentence is wrong.
  - quote: `**Fonts.** No font is shipped, and no family is set except `monospace` for log times.`
  - evidence: crates/desktop-shared/qml/Theme.qml:22-23; `git ls-files | grep -E '\.(ttf|otf|woff2?)$'` is empty.
- L369 [wrong-value] The WEB_CLIENT.md lines have moved: the words bridge is now :541, the frontend verdict :46-62, pg-client in every client :352-353, and the 27.7 MB figure :487. Line 371 cites the threaded build at :452-457 (now about :463-472), and phase 8 (line 438) cites the gate at :493-499 (now :506). Also, the web design's assumption is about pg-client, while the words now live in pg-wording, which the wasm32 check does not cover.
  - quote: `(SF-02, `WEB_CLIENT.md:528` is the only mention of the words bridge). ... (`WEB_CLIENT.md:44-62`) ... (`WEB_CLIENT.md:347-348`) ... (SF-24, `WEB_CLIENT.md:474`). The spike's `.wasm` is 27.7 MB (`WEB_CLIENT.md:474`)`
  - evidence: docs/webclient/WEB_CLIENT.md:541 'KeyMap and Words'; :352-353; :487 '27.7 MB of .wasm'; :467-472 threads; :506 '**The gate.**'.
- L379 [wrong-value] There are two files, in crates/wording/locales. Line 402's onboarding steps also cite `words.rs:33` (now :30), 'the three files' and `command_line.rs:271-273` (now crates/desktop-shared/src/command_line.rs:285-286).
  - quote: `` One folder per locale, with the same three files as the English one: `crates/client/locales/<tag>/text.ftl`, `ui.ftl` and `cli.ftl` ``
  - evidence: crates/wording/locales/en/{text,ui}.ftl; crates/wording/src/words.rs:30.
- L387 [wrong-behavior] Today's code does not silently drop a bad English file. `english()` debug-asserts on a syntax error and on a repeated id, and a release build keeps the partial resource (words.rs:41-49). 3.1 line 47 already says so.
  - quote: `A file with a syntax error is an error, not a silent drop (today's `words.rs:40` drops it).`
  - evidence: crates/wording/src/words.rs:41-49 (try_new Err branch: debug_assert!(false, ...); resource kept; debug_assert!(added.is_ok())).
- L389 [wrong-value] `ui` is at words.rs:57. The use counts are now 7 `$count`, 36 `$text` and 12 `$other`. Check 4's refused-reason codes 'at text.ftl:93-112' (line 390) also points at a file that has since grown.
  - quote: ``ui.ftl` entries may use only `$count`, `$text` and `$other`, which `words::ui` passes (`words.rs:51`), and `ui.ftl` uses exactly those three today (4, 24 and 10 uses)`
  - evidence: crates/wording/src/words.rs:57; `grep -o -E '\$(count|text|other)' ui.ftl | sort | uniq -c` gives 7, 36, 12.
- L416 [status-stale] The WTFPL entries are gone from deny.toml. They were eval-only exceptions for ffmpeg-next and ffmpeg-sys-next, removed in 88efbabd (2026-11-23, 'the root carries no eval-only entries'). The allow list now also has 0BSD, BSD-2/3-Clause, CC0-1.0, ISC, MIT-0, Unlicense, Zlib and Apache-2.0 WITH LLVM-exception.
  - quote: ``cargo deny check licenses` was run on 2026-11-14 and passes, so the slash spellings are accepted (WT-08 closed). Its `WTFPL` warning is handled in phase 0.`
  - evidence: deny.toml:16-32 (no WTFPL); `git show 88efbabd -- deny.toml` removes the `allow = ["WTFPL"]` exceptions.
- L431 [status-stale] The key hints and the Qt buttons are already done. `Line`, the CLI and dups.rs:56 no longer exist. The formatDateTime call is at crates/desktop-shared/qml/InboxPanel.qml:253. The check column's 'no user-visible literal remains in keys.rs, command_line.rs or alert.rs' is already true for keys.rs and alert.rs.
  - quote: `Move every item in 5.2's list into `Message`, `Line`, `Notice` or `words` entries, in English, with the same wording. Replace the QML concatenations and the English key hints. Replace the two Qt buttons with Words entries. Keep the CLI's help and error text in English (3.5). Add the largest-groups line (`dups.rs:56`) as a `Line` variant with an entry. Pin `InboxPanel.qml:326` to a fixed locale`
  - evidence: crates/client/src/keys.rs:421-441; SaveViewDialog.qml:40, 46; crates/desktop-core/src/alert.rs:6; InboxPanel.qml:253; dce78ba0.
- L433 [missing-path] There is no CLI to apply the pseudo-locale to.
  - quote: `The six checks of 5.9 (check 4 includes the plural sampling), the `with_locale` helper, the pseudo-locale for the CLI, and the broken fixture locale. | ... the CLI pseudo test shows accented output.`
  - evidence: dce78ba0 removed crates/cli.
- L435 [status-stale] The Yandex `Unexpected` literals are typed (22940ebc). The scanner's busy state is a typed `ScanError::Busy { root, holder }`, with only its Display still English. `dups.rs:56` (the CLI) is gone. The `notice.rs:443-447` comment ref is now :797-802.
  - quote: `Convert the crop refusals (`crates/edit/src/crop.rs:21-27`, user-visible), the Yandex `Unexpected` literals, `CatalogRebuilt.why` to a code, the scanner's busy message to a typed variant, ... and `dups.rs:56` to typed errors.`
  - evidence: crates/yandex/src/types.rs:24; crates/scan/src/error.rs:77-81, 157; crates/model/src/notice.rs:797-802.
- L440 [status-stale] The WTFPL entries are gone (88efbabd). The stale links are fixed: the README and PLAN.md links resolve, NOTIFICATIONS_PLAN has no `pg_app::Note`, and REFACTOR_PLAN was corrected at d28e2f72^:752-753. The `args.rs:137` item is moot. Only the NUMBER()/DATETIME() comment (now words.rs:34) and the recount are still open. The seam-commit item is also done (56bd08c).
  - quote: `It prints one warning, that the `WTFPL` allowance in the `[licenses]` `allow` list matches nothing. Remove that allowance in phase 0. The other phase 0 items are still open: the 3.10 counts, the stale links, and the `words.rs:37` comment.`
  - evidence: deny.toml:16-32; link check of README.md and docs/plans/PLAN.md finds no missing targets; crates/wording/src/words.rs:34.
- L446 [renamed-or-moved] The Sources lists (lines 446-458) name many paths that no longer exist. Among them: crates/client/src/text*, crates/client/locales/en/cli.ftl, crates/client/clippy.toml, crates/client/tests/describe_pseudo.rs, every crates/desktop/src file except lib.rs, crates/desktop/cpp/gui_app.cpp, crates/cli/src/*, crates/edit/src/rewrite/bmp.rs, crates/log/src/record.rs, crates/desktop/resources/*, crates/catalog/src/schema.rs (for DDL), and the 34 files in crates/desktop/qml.
  - quote: `Read directly for this document: `crates/client/src/text/words.rs` (lines 1-135)`
  - evidence: A path existence check: all of these report MISSING; current homes are crates/wording/*, crates/desktop-{core,shared,gallery,search,library}/*, crates/codec/src/rewrite/bmp.rs, crates/log/src/pipeline/record.rs, crates/desktop-shared/resources/*, crates/catalog/src/baseline.sql.

**Owner decisions:**

- {"line":276,"question":"The user-facing CLI was removed (dce78ba0) and replaced by the unshipped developer tool pg-driver. Should the design drop every CLI element, or move any of them to pg-driver? The CLI elements are: the CLI `--locale` and its step-2 prefs read, `cli.ftl` and `Line`, the 'CLI stays English, help included' decision, the CLI's stderr as a user surface for `CacheStartedOver.detail`, and phase 3's CLI pseudo test.","context":"crates/gallery/src/main.rs:1-2 says the library's command line is gone; crates/driver/src/lib.rs:3 says pg-driver 'is not shipped'. The doc's 2026-11-14 decisions (3.5, 5.2, 5.5, phases 3 and 5) assume a shipped CLI."}
- {"line":311,"question":"Where should the locale-aware `Numbers` formatter and the `Locale` value live, now that pg-client is `no_std` and the seam is the std crate pg-wording? Should `words.count` and `group_digits` become that formatter?","context":"The decision says 'one formatter in pg-client'. The code already has one English-only formatter: `pg_wording::group_digits`, reached from QML through `words.count` (crates/desktop-shared/src/bridges/words_bridge.rs), and all `Qt.locale()` calls are gone. So the decided item is half-built, in a different crate."}
- {"line":18,"question":"Should pg-wording be added to the lint's wasm32 check (tools/lint.py:45 checks only pg-model and pg-client), since 5.8's web design relies on the words compiling to WASM?","context":"crates/wording/Cargo.toml says 'it builds for wasm32 with the client', but no lint or CI step checks that; the doc's claim that the seam is wasm32-checked rested on the seam being in pg-client."}
- {"line":335,"question":"The scanner's busy state is now a typed `ScanError::Busy { root, holder }`, but its Display is still English. Does it still reach a user surface, and if so, is phase 5's 'typed ScanBusy' item closed or only half done?","context":"crates/scan/src/error.rs:77-81 has the typed variant, and :157-158 has the English Display. The doc's RS-13 item predates this."}

## LIVE_SCAN_VIEW_PLAN.md 1-340

agent a465f85d67ce08186

**Summary:** The plan is still accurate in substance: none of its 15 steps has landed, and the desktop, client, QML and browse citations still match HEAD. Its catalog and scan side is out of date, though. About 20 line citations in walk.rs, writers.rs, pair.rs, seen_count.rs, run.rs, tx.rs, scan/tests.rs and BOUNDED_MEMORY_PLAN.md moved after e052e396. The plan also never mentions the settled-at-write first-import mechanism (77b557b0, 856bea70), which changes its Context claim and the design of step 2.

- L3 [stale-commit-or-date] The record header vouches for content as of e052e396, but most of the code it cites has changed since then: walk.rs, writers.rs, pair.rs, seen_count.rs, tx.rs, run.rs, scan/tests.rs and BOUNDED_MEMORY_PLAN.md all moved. 16 commits landed after e052e396, including 77b557b0 (settled first-import writes), 34674adb, 1f962907 and 856bea70.
  - quote: `> Record: content as of commit `e052e396`, 2026-12-08.`
  - evidence: `git log --oneline e052e396..HEAD` lists 16 commits. `git diff --stat e052e396 HEAD` shows writers.rs with 811 lines changed in 856bea70 alone, plus changes to pair.rs, seen_count.rs, walk.rs, run.rs, tx.rs and scan/src/tests.rs.
- L5 [stale-commit-or-date] Many line citations no longer match HEAD. Code was inserted above them in walk.rs, writers.rs, pair.rs, seen_count.rs, tx.rs, run.rs and scan/tests.rs (see the per-line findings below).
  - quote: `Line citations were checked against `main` at `e052e396` (2026-12-08).`
  - evidence: For example, write_batch was at walk.rs:704 at e052e396 and is at walk.rs:838 now. ScanWriter::enter moved from writers.rs:469 to 677. SeenCount::add moved from seen_count.rs:63 to 177.
- L14 [status-stale] `settle_batch` and `commit_batch` do not exist, so "Not started" is right for the general rule. The row does not record that settled-at-write marks have since landed for first imports. A walk of a folder with no link writes its new files `unpaired = 0` and marks them SETTLED (2) in temp.scan_seen, and a continued first import does the same for the folders it makes. FAST_FIRST_IMPORT_PLAN step 6 lists "LIVE_SCAN_VIEW_PLAN step 2 (first imports are settled at write time)" as a docs update it owes this plan, and that update has not been made.
  - quote: `| 2 | Pair as you go: `settle_batch`, `Tx::commit_batch`, settled marks, clear stamps `changed` | Not started | — | Equivalence property test first (Verification) |`
  - evidence: Commit 77b557b0 ("a walk of a folder with no link writes its new files settled"). Commit 856bea70 (Settling::NewFolders, FAST_FIRST_IMPORT row R1). crates/catalog/src/seen_count.rs:24 `SETTLED: i64 = 2`, :31-47 `enum Settling`. writers.rs:166-172 FLUSH_FILES writes `unpaired = NOT (?1 AND folder_id > ?2 …)`. writers.rs:298 `unsettle`. docs/plans/FAST_FIRST_IMPORT_PLAN.md:29, :42 and :658.
- L31 [wrong-value] write_batch is no longer at walk.rs:704. The 10 000 figure is still right (pace.rs BATCH = 10_000).
  - quote: `The rows are already committed every 10 000 entries (`write_batch`, `crates/scan/src/walk.rs:704`)`
  - evidence: `grep -n 'fn write_batch' crates/scan/src/walk.rs` gives 838 (and 1531 for the Walker method).
- L35 [wrong-behavior] This no longer holds for every walk. A walk of a folder that held no link when it began (a first import), and a walk that continues a stopped first import (for the folders it makes), write new files settled (`unpaired = 0`). Those rows are final at commit and the end pairing never reads them. Only other walks write new files unpaired, or a settling walk after a displace un-settles it.
  - quote: `A file the scan has just added is `unpaired` until the end-of-walk pairing (`crates/catalog/src/pair.rs`).`
  - evidence: crates/catalog/src/seen_count.rs:13-19 (module docs on Settling). writers.rs:159-172 (FLUSH_FILES: "each unpaired … or settled by the walk's rule"). writers.rs:794-795 (record_file docs: "or settled when the walk's rule settles it"). roots.rs:593-619 (`holds_no_link`).
- L35 [wrong-value] The sentence "A fresh row with children is never paired" is on pair.rs line 21. Line 20 starts the paragraph with the candidate-count rule.
  - quote: `A fresh row with children is never paired (`pair.rs:20`)`
  - evidence: crates/catalog/src/pair.rs:20 is "//! A candidate counts when it matches exactly one row…". Line 21 is "…A fresh row with children is never paired: pairing deletes it…".
- L37 [contradiction] The 53.6 s figure was not measured on today's links count. It was measured on 2026-12-01, before the files/links split of 2026-12-03, on an earlier query over the whole files index. BOUNDED_MEMORY_PLAN row 7.11 says the figure "is from an earlier whole-files query and is not re-measured". The 559k (559,138) is the number of folder rows, not the number of links counted.
  - quote: `The tree read is a count over all links, 53.6 s cold at 559k.`
  - evidence: docs/plans/BOUNDED_MEMORY_PLAN.md:303 (row 7.11) and :1922-1924 ("Measured 2026-12-01 … 53.6 s cold, scanning the whole files index … The folder rows alone … the build reads 559,138 rows"). Commit ae11be8c (2026-12-03) "Catalog: files and links split, every reader on links".
- L75 [wrong-value] The line numbers moved. ScanWriter::enter now starts at writers.rs:677 and record_file at :800. The holds/holds_file calls in write_batch are now at walk.rs:894-916.
  - quote: `(`crates/catalog/src/writers.rs:469-504, 559-…`, called at `crates/scan/src/walk.rs:758-780`)`
  - evidence: `grep -n 'pub fn enter\|pub fn record_file' crates/catalog/src/writers.rs` gives 677 and 800. walk.rs:894 `writer.enter(…)` and :913-916 `writer.record_file(… holds.holds_file …)`.
- L78 [wrong-value] places_of moved.
  - quote: `a new folder row's `places_of(identity)` (`writers.rs:507`)`
  - evidence: crates/catalog/src/writers.rs:715 `fn places_of(&mut self, identity: FileIdentity)`.
- L79 [wrong-value] link_to_move moved.
  - quote: `its `unseen_links` places (`link_to_move`, `writers.rs:212-236`)`
  - evidence: crates/catalog/src/writers.rs:411-435 `fn link_to_move(`.
- L95 [wrong-value] fresh_rows' columns now live in a separate const, FRESH_ROWS, at pair.rs:927-938 (added by commit d1dd589e). The fn fresh_rows is at :956. The statement also now requires `files.volume IS NOT NULL` and tests the root through `link_folder_under_root!`.
  - quote: `It reads them with `fresh_rows` columns (`:938-948`)`
  - evidence: crates/catalog/src/pair.rs:926-938 `const FRESH_ROWS` and :956 `fn fresh_rows`.
- L99 [wrong-value] all_volumes is now at pair.rs:914. Line 912 is its doc comment.
  - quote: `It reads `all_volumes` once per batch (`:912`).`
  - evidence: crates/catalog/src/pair.rs:914 `fn all_volumes(tx: &Transaction)`.
- L102 [wrong-value] replace moved.
  - quote: `|T| = 1: `replace` (`:1116`).`
  - evidence: crates/catalog/src/pair.rs:1124 `fn replace(tx: &Transaction, rules: PathRules, id: i64, from: &Fresh, …)`.
- L105 [wrong-value] SAME_NAME moved by one line.
  - quote: `The place query seeks `links_mn` like `SAME_NAME` (`:867`).`
  - evidence: crates/catalog/src/pair.rs:868 `const SAME_NAME: &str = concat!(`.
- L114 [wrong-value] FLUSH_FILES moved. It still orders by n.
  - quote: `batch order = id order (`FLUSH_FILES … ORDER BY n`, `writers.rs:59`).`
  - evidence: crates/catalog/src/writers.rs:166-172 (`const FLUSH_FILES` … `ORDER BY n` at :171).
- L118 [wrong-value] flush_staged has moved and been reworked. It is now `flush_staged(conn, marks, stage)` at writers.rs:206-254. It writes an in-memory Stage and reads `RETURNING id, volume, file_ref, unpaired`, so each new id comes back with whether it was written settled.
  - quote: ``flush_staged` (`:80-119`) returns the new ids it already reads by `RETURNING`.`
  - evidence: crates/catalog/src/writers.rs:172 (`RETURNING id, volume, file_ref, unpaired`) and :206 `pub(crate) fn flush_staged(conn: &Connection, marks: &Marks, stage: &Stage)`.
- L121 [wrong-value] SeenCount::add is now at seen_count.rs:177-187, not 57-69. The described mechanism also partly exists already: `Marks::count(inserted, unpaired)` counts a settled insert as seen but not fresh, and `Marks::unsettle` moves settled rows back to fresh. So settled rows are kept out of `fresh` from the start, rather than subtracted later.
  - quote: `**`crates/catalog/src/seen_count.rs`:** `Marks` counts settled rows; `SeenCount::add` subtracts them from `fresh` (`:57-69`), so the end pass's total is net.`
  - evidence: crates/catalog/src/seen_count.rs:102-108 (`Marks::count`: fresh only when `unpaired`), :123-127 (`unsettle`) and :177 (`pub(crate) fn add`).
- L124 [wrong-value] classify moved.
  - quote: `so `classify` (`crates/scan/src/run.rs:229`) still hands committed ids over on failure.`
  - evidence: crates/scan/src/run.rs:271 `fn classify(error: Error, pairing: Box<Pairing>) -> ScanError`.
- L125 [wrong-value] The assignments moved.
  - quote: ``walk_leased` absorbs the end pass instead of assigning (`:2180,2183`).`
  - evidence: crates/scan/src/walk.rs:2360 `Ok(pairing) => *partial = pairing,` and :2363 `*partial = failed.done;`.
- L144 [wrong-value] pacing_of moved.
  - quote: ``pacing_of` (`crates/scan/src/run.rs:116`) sets it.`
  - evidence: crates/scan/src/run.rs:129 `pub(crate) fn pacing_of(batch_size: usize, renew_every: Duration) -> Pacing`.
- L146 [wrong-value] The direct pushes into Batch have all moved.
  - quote: `set by small push methods that replace the direct pushes (`:866, 1410, 1455, 1506, 1608, 1646, 1673`).`
  - evidence: `grep -n 'batch.folders.push\|batch.reparse.push\|batch.failed.push\|batch.entries +=' crates/scan/src/walk.rs` gives 1002, 1578, 1623-1624, 1674, 1775-1776, 1814 and 1841.
- L147 [wrong-value] The two size checks moved.
  - quote: `used in `after_folder` (`:1371`) and `in_listing` (`:1658`).`
  - evidence: crates/scan/src/walk.rs:1539 (`if self.batch.entries >= self.pacing.batch` in after_folder) and :1826 (`if go && self.batch.entries >= self.pacing.batch` in in_listing).
- L148 [wrong-value] take and its call site moved. take also grew a look-ahead trace step and a ListingWait guard.
  - quote: ``take` (`:414-462`) gets a deadline and returns `Taken::Due`, so an aged batch is written while the walk waits on a slow worker listing (loop at `:2060`).`
  - evidence: crates/scan/src/walk.rs:475-536 `fn take(` and :2240-2243 (`let outcome = if pooled { … take(&pool, …)`).
- L274 [wrong-value] The cited doc lines have moved. writers.rs:55 is now STAGE_ROW and :547 is inside the ScanWriter struct. The FLUSH_FILES doc is now at :159-165 and the record_file doc at :785-798. The Tx::commit doc is at tx.rs:95-98. Both writers docs already mention the settled case.
  - quote: ``crates/catalog/src/writers.rs:55,547`, `crates/catalog/src/tx.rs:83`, `seen_count.rs`;`
  - evidence: crates/catalog/src/writers.rs:159-165 (FLUSH_FILES doc), :785-798 (record_file doc) and tx.rs:99 `pub fn commit(self)` with its doc above it.
- L282 [wrong-value] BOUNDED_MEMORY_PLAN.md gained three lines above these passages: rows 3.1.4b and 3.1.4c, and a line in the Validate pass. The same text is now three lines lower.
  - quote: ``BOUNDED_MEMORY_PLAN.md:1735-1743` (stamp rule), `:1783`, `:1811`, and row 7.11 (`folders.present` now read).`
  - evidence: `git diff e052e396 HEAD -- docs/plans/BOUNDED_MEMORY_PLAN.md` shows the additions. The text that was at 1735-1743, 1783 and 1811 at e052e396 is now at 1738-1746, 1786 and 1814.
- L287 [wrong-value] The test moved.
  - quote: `against the existing 200k-walk hold-bound test (`crates/scan/src/tests.rs:874`).`
  - evidence: crates/scan/src/tests.rs:910 `fn no_write_transaction_of_a_200_000_file_walk_holds_the_lock_long()`.

**Owner decisions:**

- {"line":106,"question":"When settle_batch clears a row, should its temp.scan_seen mark become 0 (as the plan says, `UPDATE temp.scan_seen SET unpaired = 0`) or SETTLED (2), as the settled first-import writes use? And how should settle_batch interact with a settling walk's `unsettle` on a displace?","context":"Since 77b557b0, a mark of 2 (`seen_count::SETTLED`) means \"a new row this walk wrote settled\". `writers::unsettle` (writers.rs:298-309) makes exactly those rows unpaired again when a displace happens. A mark of 0 means a known file. If settle_batch writes 0, a later displace will not un-settle the rows it cleared. If it writes 2, they will be un-settled and handed back to the end pairing. The plan was written before this mark existed, so it doesn't choose."}
- {"line":90,"question":"Should step 2 (settle_batch) build on the `seen_count::Settling` mechanism that landed, or stay a separate per-batch pass? Should it apply to first imports at all?","context":"First imports, and the new folders of a continued first import, are already settled at write time inside FLUSH_FILES (writers.rs:166-172, `Settling::All` / `Settling::NewFolders`), with equivalence tests `a_settled_first_walk_ends_as_the_one_the_pairing_decides` and `a_continued_first_import_ends_as_the_one_the_pairing_decides` (pair.rs:2639, :2777). FAST_FIRST_IMPORT_PLAN.md:625 and :722 say steps 2 and 3 have nothing to hide on a first import (\"rescans as planned\"). The plan's step 2 text and its Verification (lines 299-300) don't take this into account. The owner must decide whether settle_batch is a further Settling rule, whether it skips settling walks, and whether its property test reuses the landed first-walk equivalence tests."}
