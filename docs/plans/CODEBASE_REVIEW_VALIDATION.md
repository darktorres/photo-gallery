# Codebase review validation

<!-- markdownlint-disable-file MD060 -->

Validated 2026-11-20. The codebase review recovered 1,451 findings (RV-0001 to RV-1451). Each one was checked against the code it cites, and each got one verdict: CONFIRMED, PARTIAL or REFUTED. This page records the verdicts, and the reason for every partial or refuted one.

The checks ran against the working tree at HEAD `3f9ae1b0`, which had uncommitted changes (the catalog classify work and others). A verdict can reflect those edits.

This is a dated snapshot, not kept current: the verdicts and the line cites in them are as of 2026-11-20. Later renames are not reflected in them. For example, the thumbs pending span is now `pending.thumbs` (`crates/thumbs/src/lib.rs:217`), and the mark_missing spans are `pass.mark_missing` and `mark_missing.*` (`crates/catalog/src/roots.rs`).

## Result

| Severity  | CONFIRMED | PARTIAL | REFUTED | Total    |
|-----------|-----------|---------|---------|----------|
| high      | 48        | 1       | 1       | 50       |
| medium    | 360       | 32      | 7       | 399      |
| low       | 883       | 105     | 14      | 1002     |
| **Total** | **1291**  | **138** | **22**  | **1451** |

The CONFIRMED count includes RV-0042, which is flagged for removal below.

## Method

- Each validation batch was read in full. Every cited site was checked against the tree with grep, sed or a build check, and every named path, symbol, count and quoted text was looked up. No spot-checks.
- CONFIRMED: the live code or file supports the claim. PARTIAL: part of the claim holds, or a premise was not verified. REFUTED: the cited text resolves, or the premise is wrong.
- Archived third-party HTML was judged as source text.

## Fix needs (2026-11-27, status updated 2026-11-28)

What each open finding needs, worked out on 2026-11-27 against HEAD `74f4fbff` plus uncommitted edits. The code
went on changing during the pass, including commits `a5c9b239` and `49e1cc6c`, so re-check a finding against the
tree before fixing it. The method was reading code, docs and history; nothing was built, tested or
run apart from file hashing. Each open finding's row in the "Partial" and "Confirmed" tables has a "Needs" cell:
the action, the proper fix, the files, the evidence and any shared fix it belongs to, which is defined under
"Shared fixes". Recommendations favour the most proper design over the smallest change. The cells replace the
earlier fix pass's `[blocked: ...]` tags, many of which only recorded that parallel agents had split the files.

Status, recorded on 2026-11-28 after the implementation pass. The Fixed, Done and Nothing to do rows were removed from the Partial and Confirmed tables that day; they are in git history at commit `b1a0f844`. A later pass removed 14 more fixed rows; what remains is 3 **Partly fixed**, 1 **Not fixed** and 23 **Decide**. The changes of that later pass passed the type check, `just lint`, the workspace tests (1,826, none failing), the tools tests (256; capture 36 still fails) and the eval tests (56). **Fixed** means the change is in the tree; it is not a review of the change against the running app. **Done** meant the premise already held, so nothing changed. The tables still show what is missing in each row's Needs cell.

| Area                 | Findings (2026-11-27) | Fixed | Partly fixed | Not fixed | Decide | Done | Nothing to do |
|----------------------|----------------------:|------:|-------------:|----------:|-------:|-----:|--------------:|
| Storage              |                    56 |    47 |            0 |         0 |      1 |    8 |             0 |
| System crates        |                    47 |    39 |            1 |         0 |      1 |    6 |             0 |
| Desktop UI           |                    46 |    38 |            1 |         0 |      2 |    5 |             0 |
| Tools and CI         |                    34 |    29 |            0 |         0 |      2 |    3 |             0 |
| Eval                 |                    52 |    44 |            1 |         1 |      2 |    4 |             0 |
| Design and plan docs |                    34 |    15 |            0 |         0 |     15 |    2 |             2 |
| Archived pages       |                    63 |     3 |            0 |         0 |      0 |    0 |            60 |
| **Total**            |               **332** |  **215** |        **3** |     **1** |   **23** | **28** |        **62** |

Of the 13 high-severity findings open on 2026-11-27, 11 are decisions about the web client design docs (still
Decide), and 2 were fixes: RV-1072 and RV-1162, both now Fixed. The 22 refuted rows need nothing.

### Fix first

Status on 2026-11-28, item by item. Each item's problem is described as it was on 2026-11-27.

1. **Archived page bytes: partly fixed.** `.gitattributes` now marks `docs/research/*.html` and `*.ipynb` as
   `-text`, and `tools/test_research_manifest.py` checks every pin. Capture 36 is not restored, so that test fails
   until its carriage returns are put back. The five captures (27, 40, 51, 58, 65) and capture 36 are backed up at
   `C:\Users\Torres\photo-gallery-originals\research-captures\`. Their committed copies are not re-committed with
   the original bytes.
2. **Write-back can delete the only whole copy: fixed** (RV-0770, RV-0879, RV-0891). The temp record is durable,
   and recovery checks its hash and before-state.
3. **A failed catalog rebuild can leave an empty library: fixed** (RV-0760), before the baseline edit.
4. **Read errors become results: fixed** (RV-0872, RV-0873). An unreadable file is no longer a recorded failure,
   and a mid-stream video read error is an error, not a frame.
5. **Lint gates skip production code: fixed** (RV-0956). `tools/rustsrc.py` now reads Rust text for all gates.
6. **The eval cannot find its test set: fixed** (RV-1162). The default `DATA_ROOT` and the test set's paths agree.
7. **The encoder harness is broken: fixed in source** (RV-0632, RV-0934). The libjpeg `src/` include path and the
   limit in test 5 are corrected. The C++ harness has not been built.
8. **Lane races and hangs: fixed** (RV-0828, RV-0821, with the RV-0824 test). Dropping a stuck service no longer
   blocks.

### Decisions for the owner

Each has a recommendation; the full reasons are in the findings' "Needs" cells. All 16 are still open: none was
taken, so the rows they gate are unchanged.

1. **File ids and web sync schema** (RV-0528, RV-1406). Recommend: keep `AUTOINCREMENT`, which the baseline
   already has, drop "migration 10", and make sync schema changes in `baseline.sql` before the first release.
   This replaces the accepted "after cutover" answer. Rejected: removing it (a reused id shows another photo); a
   later migration (a second schema path).
2. **Web change stamping** (RV-0529, RV-1158). Recommend: one change feed in `baseline.sql`, shared with the
   desktop grid: complete `changed` stamps, a log of removals and renames, a bulk epoch and a behavioural test.
   Rejected: web-only tombstones; a writer-side `touch()`.
3. **Image cache headers** (RV-0531, RV-1082). Recommend: `private, max-age=31536000, immutable` for a response
   whose URL names its exact bytes, `no-store` for everything else, shipped after stored hashes are honest. Cost:
   a revoked device keeps cached images up to a year. Rejected: 7 days on an mtime key; `no-cache` with ETag;
   `public`.
4. **Thumbnail URL key** (RV-0532, RV-1083). Recommend:
   `/api/images/{catalog_id}/thumb/{THUMB_OUTPUT_VERSION}/{file_id}@{content hash}.{turns}/{height}`. Rejected:
   mtime keys; `THUMBS_VERSION`; pending turns in the key.
5. **View routes** (RV-0533, RV-1084). Recommend: one versioned `/api/images/.../view/...` family with `fit`,
   `tile` and integer-pixel `region`, and no query strings. Rejected: the three other families in the docs.
6. **Real Size setting** (RV-0559, RV-1164). Recommend: keep it as a per-device preference, off by default, and
   amend "removed". Rejected: removal; a desktop-only route; per user.
7. **How docs cite code** (RV-0386, RV-1431, RV-1432). Recommend: declare each doc live or record. Live docs
   cite path and symbol with no line numbers, checked by a lint; records get a date and commit and are not
   re-cited. Cost: about 70 line cites and 15 paths. Rejected: re-citing some 5,400 cites.
8. **Misspelled dataset folder** (RV-0664). Recommend: rename it to `similar_but_not_dups`, which needs you to
   rename it on disk, with a one-off rewrite of stored run paths. Rejected: keeping the typo.
9. **Encoder thresholds** (RV-1278). Recommend: claim only what history shows (the one-sided band was set after
   seeing results), and confirm on a new sample when the encoder is integrated. Rejected: rerunning the same
   sample.
10. **Linux file systems** (RV-0870). Recommend: an allow list of known local ones, with `fuseblk` only for
    NTFS. Rejected: adding FUSE to the deny list.
11. **Unreadable preferences file** (RV-0746). Recommend: never move or overwrite it, run on defaults with
    write-back forced off, and refuse saves with a notice. Rejected: today's move-aside; refusing to start.
12. **A typed "1,234"** (RV-0779). Recommend: refuse it when a comma is followed by exactly three digits after a
    non-zero integer part. Rejected: reading it as 1234; leaving it as 1.234.
13. **Temporary CI diagnostics** (RV-0019, RV-1325). Recommend: remove both and their `--timings` flags.
14. **RV-0146.** Its site could not be found. Recommend: close the row.
15. **Saved third-party pages** (no finding ID). Recommend: keep the manifest (URL, date, hash, archive link),
    keep the originals outside the repo, and remove the saved pages from it. Deleting them, submitting URLs to an
    archive service and purging history each need your approval. Rejected: keeping them with `-text`; URL and
    hash with no saved copy.
16. **Personal data in git history** (RV-0042, below). Recommend: one history rewrite, covering the removed pages
    too if decision 15 purges them. Not checked: where else the old history has been copied.

### Order and shared changes

The ordering rules were followed in the 2026-11-28 pass: RV-0760 went in before the baseline edit, the baseline
edit went in once, and RV-0823 and RV-0828 went in together. The one-change-each groups went in as one change each,
except where a row below is still Partly fixed or Not fixed. Those are RV-0084 and RV-0140 (no test or merge yet),
RV-0812 (point lane not complete), and RV-0285 (duplicate lines not removed).

### Found during this pass, with no finding of its own

Not reproduced unless said otherwise.

Status on 2026-11-28, as each was listed on 2026-11-27.

- Open: the animation player has a 128 MiB frame budget (`crates/render/src/player.rs:14`), against the no-caps
  rule. No design has been worked out.
- Open: the thumbnail pass judges an entry current by mtime and rotation only, so a replacement with the same mtime
  keeps the old thumbnail.
- Open: a rename-only rescan and the time-zone rewrite do not move `files.changed`, which decision 2 relies on.
- Partly fixed: a failed stamp read erases the remembered last file. RV-0812 changes the read path, but the
  startup worker and the stale-read notice are not built.
- Fixed: a volume with no drive letter normalized to a broken relative path (`system.verbatim`).
- Fixed: `docker/check.py` omitted CI steps (RV-1180).
- Open: stale text. `docs/reference/STATIC_BUILD.md` still says Qt 6.12.0, and `SECURITY_HARDENING_FIXES.md` still
  says 100 MB.
- Open, gated by decisions: the web client docs disagree on per-listing server state and on WebSocket against
  long polling.

The targeted security pass under "Open" still needs its file list rebuilt, and was not part of this work.

## Shared fixes

These sections describe the shared fixes as planned on 2026-11-27. A shared fix that was carried out is reflected in
its rows, which are Fixed and no longer listed; the rows still open name their shared fix in their Needs cell.

### Storage

- **storage.baseline-edit** (RV-0051, RV-0084, RV-1256, RV-1412, RV-0095, RV-0879): one edit of `baseline.sql` (unquoted tables, `AUTOINCREMENT` scans, new `file_writes` columns, `thumb_failures` view dropped, comments), so existing catalogs rebuild once. Add `scans` to `carry_sequences`; keep new columns nullable without `CHECK`; verify with the rehearsal test on a catalog copy.
- **storage.stored-path** (RV-0047, RV-0094, RV-0275, RV-1014, RV-1359): `PathRules::parse_stored` with one typed damaged-path error and wording; catalog and crop use it.
- **storage.wal-merge** (RV-0098, RV-0875, RV-1360): `pg_dbfile::merge_wal` reads the busy column; every truncate checkpoint goes through it.
- **storage.probe-kit** (RV-0040, RV-0046, RV-0057, RV-1032, RV-1361): fixture openers for the catalog's real connection settings, plus `examples/probe/mod.rs` for the shared helpers.
- **storage.read-bench** (RV-0140, RV-0141, RV-1128, and RV-1382): both read benches in `pg-bench` over one shared module, opening through a `pg-platform` read hint.
- **storage.write-recovery** (RV-0879, RV-0891): record hash and before-state with the temp; recovery verifies them and shares the fresh copy's tail. Pairs with RV-0770, which makes the record durable.
- **storage.cache-identity** (RV-0877, RV-1018): one ownership judgement in `pg-dbfile`; only the owner's application id proves ownership.
- **storage.writer-giveup** (RV-0024, RV-1166): one comment correction.
- **storage.unsupported-count** (RV-0158, RV-0997): remove the count end to end.
- **storage.holder-harness** (RV-0161, RV-1131): `pg_testkit::holder` with one set of variable names.
- **storage.thumb-height-literal** (RV-0327, RV-1366): const-checked `ThumbHeight` literal constructor.

#### Storage notes

- RV-0813's mapped file is wrong: the test is `crates/desktop/tests/qml/tst_gridrow.qml`, not the catalog's browse tests. Its failure mode was emulated with double arithmetic in Python, not run in Qt.
- RV-0770 and RV-0879 meet: under NORMAL, a power loss can drop the temp record, after which `writeback/src/lib.rs:576` deletes the temp as a leftover while the original may be part-written. Traced by reading, not reproduced.
- Found while tracing: the `pending_thumbs` perf bench measures the ATTACH query the app no longer runs (covered under RV-0095), so the shipped merge has no perf gate.
- `crates/catalog/src/lookup.rs:101-103`: `file_path_of`'s doc sentence sits on `stamp_of` (same kind of slip as RV-0090).
- RV-0795 is fixed but untested for a surviving earlier copy; `crop/src/lib.rs:510` (`tag_copy` "the published copy") and `library/tests/crop_tags.rs:37` still describe the old order. `publish` (crop/src/lib.rs:520-527) still renames without `sync_all`; SECURITY_FLOW_REVIEW SEC-084 tracks that.
- RV-0084's lease-reuse path needs a walk still alive after its folder's removal finished (another process, or an unparked walk); established from the code only.
- Not verified: that the pinned rusqlite fork builds with the `trace` feature (RV-0758); that the examples' `required-features` fits `just lint` (RV-1361); which Linux file systems the container's tests sit on, relevant to RV-0870's allow list.

### System crates

- **system.clock** (RV-0029, RV-1347): `pg_platform::clock` is the only wall-clock reader (seconds and milliseconds); log and perf call it, yandex receives the time as a parameter, aliases go, and a clippy disallowed method keeps it so.
- **system.verbatim** (RV-0287, RV-1353): `platform::native` alone owns the verbatim prefixes and one verbatim-to-plain and verbatim-drive rule over bytes or UTF-16 units; names, picker shell and scanner use it; boundaries forbids the literal elsewhere.
- **system.windows-module-names** (RV-0290, RV-1139): every `cfg(windows)` implementation module in pg-platform is `windows`, enforced by `tools/boundaries.py`.
- **system.fs-magic** (RV-0312, RV-1386): magic numbers only in `pg_platform::dir`; the scanner tests its `FsKind -> RefusedReason` policy.
- **system.library-test-fixtures** (RV-0246, RV-1391): `library/tests/common` holds options and the scanned/borders setups, testkit the marked letterbox; all library tests use them.
- **system.visible-skip** (RV-0799, RV-0837): `testing::skip` bypasses libtest capture, and `testing::require` fails under `PG_REQUIRE_TOOLS` for capabilities CI must have.
- **system.video-io-errors** (RV-0872, RV-0873): the video I/O source records errors, every FFmpeg step surfaces them as one typed unreadable error, and import, hashes and thumbnails treat it as "try again", never as a result or a recorded failure.

#### System crates notes

- New defect (fixed by system.verbatim): `names::real_path` runs `without_verbatim` on a canonical `\\?\Volume{..}\x` path (a volume with no drive letter), leaving the relative path `Volume{..}\x` (platform/src/names.rs:128-141,226-227). Read from code; not reproduced.
- New defect (folded into RV-0872): the import records an unreadable file of any kind as a failed analysis, against `Class::Read`'s "nothing is recorded" and BACKGROUND_JOB_AUDIT_FIXES D7. `ImportStats` has no unreadable count, and import and hashes would share one tally key.
- `testing::skip` output is hidden for passing tests under libtest (std behaviour, not run here), so every "skipped:" is invisible in a normal run.
- RV-0760's consequence is worse than the title: a failure or crash in the gap makes the next start create an empty catalog beside the kept `.replaced` file.
- RV-0375: `docs/plans/SECURITY_HARDENING_FIXES.md:39` still says "up to 100 MB each" (SECURITY_FLOW_REVIEW.md too, a dated review). Correct the first when that plan is next edited.
- RV-0824: the trailing call exists but no test asserts that a held change reaches the hook without a later change; add one in whichever fix next touches `control.rs` (RV-0823, RV-0828 both do; implement them together).
- Order dependencies: RV-0762 and RV-0760 both edit `rebuild.rs` (do 0760 first so `Swap` wraps the new call); RV-1382 moves the file RV-0222 and RV-0826 edit; RV-0799's helper precedes RV-0837.
- Not verified: no build or test was run. RV-0146's site was not found. RV-0317's effect on the instruction baseline is expected, not measured.

### Desktop UI

- **ui.point-lane** (RV-0812): GUI_THREAD_PLAN's FIFO read lane in pg-app; it can be built before the one-writer part, using `Revisions` for stale replies.
- **ui.yandex-no-search** (RV-0027, RV-1011): one app-owned `NoSearch` case with one entry; the client's error holds client cases only.
- **ui.grid-gap** (RV-0112, RV-1370): `pg_client::layout::GAP`, used by Rust layout and exposed to QML as one constant.
- **ui.empty-folders-wording** (RV-0115, RV-1308): one Fluent sentence referenced by the longer grid message.
- **ui.key-modifiers** (RV-0132, RV-1050): one `Mods::plain()` rule for grid, viewer and panel letters and digits.
- **ui.confirm-dialog** (RV-0168, RV-0174, RV-1156): `ConfirmDialog.qml` base plus `PanelKind::Confirm`.
- **ui.mascot-count** (RV-0175, RV-0192, RV-1436): build.rs counts the files; one Rust constant; QML reads it; prose omits the number.
- **ui.picker-purpose** (RV-0195, RV-1051): `Purpose` as a bridge qenum; pairs with the RV-0169 component, which takes it as a property.
- **ui.qt-int** (RV-0797, RV-1434): rows.rs owns every narrowing to Qt's int.

The rows also name three mechanisms from the UI flow review, defined there at `30e27cb9` and since dropped from
that doc. Check what its later fixes already built.

- **Outcome path** (RV-0809): each catalog read or write in the app, client and desktop crates returns a `Result`.
  An error becomes one `Outcome` (scope, kind, detail), mapped once to a notice that appears where the user is
  looking. No site posts an ad hoc message, and no site only logs.
- **Listing state** (RV-0806, RV-0808): a listing is `Ok(rows)` or `Failed(error)`. QML shows `Failed` as an error
  state, earlier rows are kept only when marked stale, and a failed read never becomes an empty list.
- **Revisions** (RV-0190): each async request carries a revision. A reply applies only if its revision is the
  latest for its target; older replies are dropped.

#### Desktop UI notes

- Judged on the working tree, read-only; nothing was built or run.
- New: the in-app folder dialog has no size where Main.qml and YandexPanel.qml declare it (see RV-0169). By reading, it would be 0x0 at the origin on non-Windows; not run.
- New: read failures treated as absence. shell.rs:114 `stamp_of(..).ok().flatten()` then saves `last_file = None`, erasing the remembered file; shell.rs:513 `roots().is_ok_and(..)` reveals the parent of a library root when the read fails; controller.rs:61-65 drops a `find_by_stamp` error silently. controller.rs:48-50 only logs a failed `--apply-view` read. All belong to the Outcome path; fix with RV-0812.
- New: `error_text` loses error causes in desktop notices (folded into RV-1433); the viewer hint omits S (folded into RV-0783).
- New: render/src/player.rs:12-14 has a 128 MiB `FRAME_BUDGET`, which conflicts with the "no memory caps or budgets" rule; no mention found in BOUNDED_MEMORY_PLAN.md.
- RV-0746: a corrupt (parse-failed) file also ends in defaults with write-back on; the owner may want the same write-back-off rule there.
- RV-0190's helper will later carry GUI_THREAD_PLAN's catalog revisions; avoid building a second type then.
- Several mapped-file hints were wrong (RV-0247, RV-0313, RV-0847, RV-0868, RV-1173).

### Tools and CI

- **tools.rust-source-reader** (RV-0690, RV-0956): `tools/rustsrc.py` is the only reader of Rust text: a lexer mask for comments and literals, and a test-item blanker that ends each item correctly. It replaces testcut, `boundaries.production`/`item_end` and every private stripper.
- **tools.static-dir** (RV-0685, RV-1317): `pgtools.static_dir(name, option)` owns the `PG_HOME/static` default and its one message.
- **tools.msys-path** (RV-0684, RV-1402): `pgtools.static_build_environment` sets MSVC, PATH order and MSYS2 variables for both builds.
- **tools.env-loader** (RV-0701, RV-1400): one strict `.env` loader in pgtools, used by tools and eval, checked against `just`.
- **tools.qt-kit** (RV-0717, RV-1318): one Qt kit resolver with all messages, version check and tool lookup.
- **tools.fail** (RV-0718, RV-1034): `pgtools.fail` prefixes the script's name; an AST test forbids other string exits.
- **tools.pkg-modversion** (RV-0716, RV-1340): one strict pkg-config version query.
- **tools.pairing-python** (RV-0713, RV-0714): JSON probe output and a Python port of the pairing scripts with one probe module and `statistics.median`.
- **tools.ci-diagnostics** (RV-0019, RV-1325): one owner decision on the two temporary CI steps.

#### Tools and CI notes

- New defect, important: `boundaries.production` (a lint gate) mis-ends `cfg(test)` items. A brace-depth check of its matches flagged 10 sites: test-only struct fields blank following production code (crates/library/src/shared.rs:304 and :336, crates/dedup/src/join.rs:495, crates/log/src/lib.rs:178), and a `;` inside `[u8; N]` ends an item early (crates/analysis/src/pdq.rs:50). Covered by tools.rust-source-reader.
- New defect: docker/check.py says it is CI's Linux job step by step but omits cargo-deny, the eval decoders check, qmltest, test-tools and test-eval (check.py:22-65 vs ci.yml:338-399). Also stale: docker/README.md:18 names `just linux-gallery` (the recipe is `linux-driver`), and a tools/lint.py comment names a CI fuzz-smoke job that ci.yml lacks. These fit naturally into the RV-1180 edit.
- New defect (eval): eval/jpeg-decoders/sources.py:28-46 keeps any existing checkout without comparing HEAD with the pin, so a repin builds the old source. The png harness checks it (win_build.py:79-85); one shared pinned-checkout helper should serve both.
- New defect: tools/profiling/ci_setup.py:55-58 re-implements `pgtools.just_value` with its own regex.
- RV-0701 and RV-1400 edit eval/common.py; the eval group should not design that loader separately.
- Not verified: the repo.msys2.org file names and hashes (RV-0955); that `tree-sitter-qmljs` 0.3.1 builds against a current `tree-sitter` and parses every app QML file (RV-0811); the exact `just` dotenv edge rules (the conformance test must settle them); gh's null rendering was read from trunk source, not run.
- Possibly redundant, needs a static link to confirm: crates/desktop/build.rs:174-176 links the FFmpeg libraries that crates/video/build.rs already links whenever PG_FFMPEG_STATIC is set.
- Suspected, not run: `just` inside `just linux-shell` would load the Windows `.env` through `dotenv-load`, bypassing the Python container guard.

### Eval

- **eval.int8-fidelity-doc** (RV-0362, RV-1286): MODELS.md names the sample behind each cosine; a committed min/p1/n comparison script is the method; the subset run settles the full-subset figure.
- **eval.shortcut-agreement-doc** (RV-0364, RV-1287): VERIFIER.md states verifier version and motion-rule setting for each figure, banners the Pipeline section as pre-262004b, and code comments cite it instead of restating numbers.
- **eval.worker-defaults** (RV-0572, RV-0661, RV-1001): one default per role: CPU pools (common), GPU loaders (imgload), verifier threads (verify_common).
- **eval.analyze-rule** (RV-0630, RV-1346): rule and minimums once in pg-model, used by codec and eval/jpeg-decoders; one Python copy pinned by a golden size table.
- **eval.atomic-write** (RV-0883, RV-0903, and RV-0966): one `atomic_path` in `tools/pgtools.py` with unique temp and replace; completion markers written last.
- **eval.checkpoint** (RV-0884, RV-0895, RV-0945, RV-0954): stdlib `eval/checkpoint.py`: JSONL, run-identity header, torn-line skip and newline repair, used by verify, verify_synth, ann and the ImageReduce runs.
- **eval.png-harness-contract** (RV-0667, RV-0668, RV-0669, RV-0931): Rust dump supplies streams, sizes and window parameters and is the only output comparator; each language keeps one timing helper.
- **eval.encoder-test** (RV-0632, RV-0934): libjpeg supplies the oracle's tables; error-code cases completed; the two build/limit defects below fixed first.

#### Eval notes

- New defect, high for the encoder harness: `build.ps1:54-55, 76` requires `jpeglib.h`/`turbojpeg.h` directly in `rust-turbojpeg\turbojpeg-sys\libjpeg-turbo`; at the pinned fork rev (28b8b86) they are under `src\`. The path changed in 94c4dec0; the `.cmd` on disk (11-21) still used the old jpegli path. Fix: include `...\libjpeg-turbo\src` (needed by RV-0632 too). Verified against the cargo checkout, not by building.
- New defect: 1b361db7 raised `EGPU_MAX_DIM` 65500 to 65535 (encode_gpu.h:23) while test 5 (test_encoder.cpp:900-901) and README:76 expect `EGPU_ERR_SIZE` for 65501. By the code (encode_gpu.cu:1031) test 5 now fails; libjpeg's limit is 65500. Not run.
- Version drift from the a5f48b78 pin bump: eval/README.md:86, 90 and pyproject.toml:20 say onnxruntime-gpu 1.31.1 (pinned 1.32.0); JPEG_DECODERS.md says nvImageCodec 0.10.0.9 is pinned (0.10.1.12; in RV-0639). If measured versions should stay pinned instead, that is an owner choice.
- `common._load_dotenv` (common.py:26-31) does not strip quotes, unlike `pgtools.env_value`, although `.env.example` tells users to quote values with spaces. Best fixed with the RV-0906 loader rule (one loader).
- For the tools owner: `.github/dependabot.yml` still has `pip` entries for `/tools/shots` and `/tools/lint`, whose requirements files 8561ca80 deleted. Tools-side dependencies of this group: RV-0906 (`pgtools.load_env_file`), RV-0967, RV-1072, RV-1109, RV-0630/1346 (`test_ci_files.py`).
- RV-1072's blocked tag ("needs a GPU re-measure") is contradicted by the fork diff.
- Not verified: run records under the eval work dirs are on `D:\PhotoGallery`, which the brief excludes, so RV-0362, RV-0364 and RV-0367 give the settling commands instead. RV-0913's zune grayscale behaviour was not checked in library source. `eval/imagereduce_switch.py:16-17` has a stray "warning." line in its docstring.

### Design and plan docs

- **docs.citation-rule** (RV-0347, RV-0351, RV-0386, RV-0998, RV-1290, RV-1431, RV-1432): declare each doc live or record; live docs cite path plus symbol, no line numbers, existing paths and test names; records carry date and commit and are not re-cited. `tools/check_doc_refs.py` plus unit test, run by `tools/lint.py`.
- **docs.pairing-removed** (RV-0384, RV-0404, RV-1175): rewrite GUI_THREAD_PLAN Part 2 for the pairing pass, delete REVIEW row R-84, reword the OPEN_ITEMS offsets item, put record headers on built or superseded plans that still name `PdqIndex`/`Pairer`.
- **docs.callgrind-seeks** (RV-0357, RV-1425): one edit, 7,400 to 7,623.
- **docs.web-one-spec** (RV-0528, RV-0529, RV-0531, RV-0532, RV-0533, RV-0541, RV-0559, RV-1082, RV-1083, RV-1084, RV-1158, RV-1164, RV-1406): after the answers, write one normative web spec; keep TECH_DECISIONS as the decision log; turn DESIGN and RECONCILED into records (or delete, cite by `rev:path`). Routes, URL grammar, error codes and cache classes get one definition in `pg-wire` when built.
- **docs.web-ids-baseline** (RV-0528, RV-1406): ids stay AUTOINCREMENT; no "migration 10"; sync schema edits `baseline.sql` before release.
- **docs.web-change-feed** (RV-0529, RV-1158): one `changed` + `files_log` + epoch design in the baseline, owned by BOUNDED_MEMORY_PLAN 7.1, with a behavioural coverage test; count-bounded log, older clients resync.
- **docs.web-image-urls** (RV-0531, RV-0532, RV-0533, RV-1082, RV-1083, RV-1084): one `/api/images` family with content-hash keys and output-version segments; exact 200 immutable one year, all else no-store; ships after honest hashes.
- **docs.web-real-size** (RV-0559, RV-1164): one per-device preference for all clients.

#### Design and plan docs notes

- Live break found under RV-1162: since 94c4dec0 the default `DATA_ROOT` is `datasets`, but `ground_truth` and check_groups still assume the pinterest folder. A fresh `files.txt` yields no labelled groups; a cached one points at missing files. By reading; not run.
- Sync-relevant code gaps (by reading): a rename-only rescan runs `changed_file` and no trigger or writer moves `files.changed` (writers.rs:214-220, 346; baseline.sql:486-492 watches mtime, turns, missing, size only). The zone rewrite of `analysis.taken` (lifecycle.rs:573) is likewise outside `analysis_changed`.
- Possible defect (not reproduced): the thumbnail pass treats an entry as current on mtime and rotation only (thumbcache/src/reader.rs `pending_sql`), so a same-mtime, different-size replacement that keeps its row would keep the old thumbnail.
- Unlisted webclient contradictions that the consolidated spec must also settle: INCREMENTAL_SYNC records approval for per-listing server state, against RECONCILED option A (none, accepted as O16); TECH accepts a WebSocket (O27) while RECONCILED 1.1 and 4.9 specify long polling; TECH reuses the label O11 for an unrelated Yandex question (line 158).
- The cache and URL recommendations replace the "decided by default" O11(a) and depend on the accepted USN/write-path hashing work, which is not built. Without it the stored hash is empty after a pixel rewrite.
- STATIC_BUILD.md still says Qt 6.12.0; the pin moved to 6.12.1 (a5f48b78).
- Not verified: how many in-range line cites point at the wrong content (only missing files and past-end lines were counted); any browser behaviour; no build, test or linter was run. The exact sentence behind RV-0347 is not given by the row.

### Archived pages

- **captures.policy** (all 60 NOTREAL IDs): Never edit a capture's content; only restore its pinned bytes, replace it by a new fetch (new date, size, hash) or delete it. A third party's defect is not a finding; one our document repeats or relies on is fixed in our document. State this once in the ledger's "How to read it", and exclude captured pages from review scope. Retention of full pages: owner choice, see Notes.
- **captures.ledger-accuracy** (RV-0441, RV-0490, RV-0495): One ledger pass fixes rows 42, 81 and 87 as above, plus the unlisted errors in rows 68 and 79 and the row/manifest mismatch (Notes). A figure taken from a source carries its version and scope.
- **captures.byte-pins** (no listed ID; new defect, do first): Add `docs/research/*.html -text` and `docs/research/*.ipynb -text` to `.gitattributes`, store the original bytes, and pin with `tools/test_research_manifest.py`: every manifest row's bytes and sha256 match the committed file, no unlisted capture, ledger URLs and manifest URLs one to one.

#### Archived pages notes

##### Urgent: six of 66 pins do not match the committed files

Status on 2026-11-28: partly fixed (see "Fix first", item 1). The `-text` rule and the pin test are in; capture 36
is not restored, and the committed copies of the five captures are not yet re-committed with their original bytes.

- `.gitattributes` (`* text=auto eol=lf`, older than the captures) normalised CRLF on commit. Committed blobs of 27, 36, 40, 51, 58 and 65 fail MANIFEST's size and sha256; the other 60 match.
- Working tree: 27, 40, 51, 58, 65 still match the manifest. 36 is LF on disk too; adding CR to every line reproduces its pinned hash exactly.
- The differences are line endings only. 27, 51, 58 and 65 have mixed endings, so their pinned bytes cannot be rebuilt from git: this working tree is the only copy found. `git status` shows clean, so a checkout, restore or fresh clone silently loses them. Copy those files somewhere safe before any git operation on them.
- Repair order: add `-text`, restore 36's CRLF, `git add --renormalize docs/research`, run the new test. If pages are removed instead, copy these working-tree files (not blobs) to the outside store first.

##### Policy evidence

- Production: MANIFEST.tsv lists 66 rows (65 HTML, 1 notebook): method (curl; Playwright for 12, 23, 24, 47, 48, 64, which are rendered DOM, not server bytes; raw file for 05; http for 40), bytes, sha256, file, URL. Ledger dates the fetch 2026-11-11; added in e2bc8948; five files renamed in 22940ebc. No fetch or verify script exists.
- Dependents: only the ledger summaries (docs/reference/README.md and PLAN.md point at the ledger and `papers/`), and `ruff.toml:5-6`, which already calls them verbatim copies "kept as saved". No code, test or CI reads a capture.
- Root cause of these findings: the review's Method line "Archived third-party HTML was judged as source text."
- Cost of keeping: docs/research is 26.4 MB (7.5 MB packed); 1,022 script tags, 292 with external sources; one Google API key (59) and one reCAPTCHA site key (58), both the third party's; 21 distinct email-shaped strings; 17 JWT-shaped strings in captures 21, 37, 56, 63 (not analysed). Licences vary (arXiv capture is CC BY-NC-SA 4.0; vendor pages carry no licence we checked). A limited pattern check of the six browser captures found no fetching-user identity.
- Editing a capture: never proper for content, including fixing typos or stripping scripts; the file stops being evidence and the hash stops meaning anything.

##### Retention decision (owner; changes no per-ID action)

- Question: should the repo keep full third-party pages?
- Recommend: remove the HTML and notebook captures. Keep MANIFEST.tsv as provenance (URL, fetch date, method, bytes, sha256, plus an archive-link column) and keep the originals outside the repo at a path from `.env`, as `.gitignore` already does for large outputs. Precedent: for `papers/` the ledger (L117-127) kept excerpts, deleted the originals, and dropped one because its publisher forbids storing it. The test then checks manifest/ledger parity, and hashes only where the outside store is configured.
- Needs approval: deleting the files; submitting any URL to an archive service (an outside request; an archive copy will not match our hash); purging history (separate, otherwise the pages stay in old commits).
- Rejected: keep them with `-text` (cheaper, offline re-checking, but redistributes pages of mixed licence with their scripts and keys); URL and hash only with no saved copy (live pages already 404, and ledger row 100 shows the result: facts that cannot be re-checked).

##### Unlisted errors in our ledger (found while tracing)

- Row 68 says the four NeurIPS '23 tracks run "at up to about 10M points". Capture 36 has that sentence in its overview, but its streaming track uses a 30M slice of MS Turing (L258, table L327). Say three tracks are about 10M or less and streaming uses 30M.
- Row 79 says LANCIR is "8-bit only". Capture 42: it takes 8-bit, 16-bit and float buffers; only its resizing precision is 8-bit. The row's "for 8- and 16-bit images" also omits float and double.
- Manifest row 58 saves `https://www.resourcespace.com/`, which has no ledger row; ledger row 100 cites the GitHub repo and says no copy of it is saved. Add a row for the saved page (66 rows each, 65 URLs in common).

##### Classification and limits

- The brief says a small doc change that stops recurrence makes a finding FIX. The one scope paragraph (captures.policy) does that for all of them; they are marked NOTREAL because no repo claim depends on them. Retag if the lead counts that paragraph per ID.
- Many mapped-file hints were wrong; the corrected capture is named in each Evidence line ("not NN").
- RV-0455 and RV-0463 could not be located with certainty.
- Reliance check: read the whole ledger and searched tracked text outside the captures for the main source names and claim terms; not every phrase of every finding was searched across all plans.

## Flagged for removal

- **RV-0042** (CONFIRMED): a doc comment in a test fixture (`crates/catalog/src/fixture/raw.rs`) carried personal identity data copied from shell output. **[fixed]** The comment has been reworded and the tree is clean, so the reworded text is in HEAD. The values are not repeated here. They remain in git history, and purging them needs a history rewrite, which has not been done.

## Open

- **RV-0035** (PARTIAL, resolved): the "81 folders" count in the synthetic library comment is not a typo. The generator writes 80 folders (`folder-00` to `folder-79`), and the walk lists the output root as a 81st folder, so the scan's folder count is 81. The catalog keeps no `folders` row for the root, because it holds no pictures: `folders` rows are made only for folders with changed files (`crates/scan/src/lib.rs:1112`, `:1273`). The catalog therefore has 80 folder rows. The bench comment (`crates/bench/benches/ir/catalog.rs:2`) now says 80, with that reason.
- **Not covered**: the targeted pass over the 106 files that no security trace read. This report does not include it. The list of those 106 files is not in the repo: `docs/plans/SECURITY_FLOW_REVIEW.md:23` gives only the count (106 of 199 mapped files). The list would have to be rebuilt from the mapping step before the pass can run.

## Refuted (22)

| ID      | Severity | Title                                                                                 | Reason                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
|---------|----------|---------------------------------------------------------------------------------------|---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| RV-0016 | low      | pdq.rs module doc says bit-exact against Meta's Java hasher, tests use pdqhash        | pdq.rs:4-5 says the pdqhash crate "is bit-exact with Meta's Java hasher (tested against it in tests)". "It" is the pdqhash crate, and matches\_reference\_crate (pdq.rs:370) tests against pdqhash. The sentence is consistent, so the claimed misattribution is not in the text.                                                                                                                                                                                                                       |
| RV-0022 | low      | env example says just run and dev pass PG\_CATALOG\_DIR                               | The Justfile sets dotenv-load (Justfile:6), which exports the .env values, including PG\_CATALOG\_DIR (.env.example:33 is the commented-out example), into every recipe's environment. So just run and just dev do pass the variable, and the comment at .env.example:7 is accurate. The finding's "mechanism is not what it says" does not hold.                                                                                                                                                       |
| RV-0081 | medium   | drop\_gone\_write deletes a recorded temp that the module doc says is never discarded | drop\_gone\_write (queue.rs:315) has no temp check, but its only caller (writeback/src/lib.rs ~line 418) reaches it only after `if let Some((temp, _)) = &job.temp` has returned early through write\_failed. So a recorded temp is never deleted by this path, and the module doc holds in practice. The function's lack of a guard is fragile but not a live bug.                                                                                                                                     |
| RV-0130 | low      | Claim that the facet order is pinned by a test is not supported                       | facets.rs:3 says the order is pinned by a test. crates/client/tests/facets.rs:8-16 asserts ALL == [Types, Shapes, Status, Borders, Ratings, Exts], which pins the order. The QML side's hand-typed indices are a separate problem (see RV-0144), not an absence of a test for ALL.                                                                                                                                                                                                                      |
| RV-0191 | low      | Default wait of 10 seconds is written twice                                           | The test at command\_line.rs:669-670 does check both defaults. none = read(&[], None).hooks goes through the parse default at command\_line.rs:276 (unwrap\_or(10.0)), and assert\_eq!(none, Hooks::default()) compares it with the Default impl at command\_line.rs:168. If either one changes, that equality fails.                                                                                                                                                                                   |
| RV-0224 | high     | Debug eprintln left in lane probe and coordinator route                               | There is no debug eprintln in lanes.rs or coordinator.rs, and no "DBG" marker anywhere in crates/\*.rs. The cited lines are normal code: probe\_place's error arms (lanes.rs:179-183) and the lane\_names() snapshot at coordinator.rs:424, which line 431 compares. git status shows neither file modified. The finding's premise does not hold.                                                                                                                                                       |
| RV-0232 | low      | Pairing pass has two perf span names                                                  | Every pass opens a pass.\* span in its own code: pass.borders (borders/lib.rs:63), pass.hashes (hashes.rs:43), pass.import (import/lib.rs:79), pass.scan (scan/lib.rs:831), pass.thumbs (thumbs/lib.rs:212), pass.placeholders (placeholders.rs:74), pass.crop and pass.cut. Control::begin opens phase.\* for every pass (control.rs:244-252), including phase.pairing. So pairs.rs:136 pass.pairing follows the same pattern as the other passes, and the "other passes use phase.\*" claim is wrong. |
| RV-0239 | medium   | Doc names hashes\_owed; the method is owed\_hashes                                    | hashes\_owed is a SQL table (baseline.sql:184), and the queries at work.rs:527 read FROM hashes\_owed. passes.rs:154 says what is left "stays owed (`hashes_owed`)", which names the table, correctly. The method is owed\_hashes (work.rs:524), so the doc's name is the table's, not a stale method name.                                                                                                                                                                                             |
| RV-0240 | medium   | Doc names pairs\_owed; the method is owed\_pairs                                      | pairs\_owed is a SQL table (baseline.sql:180), and work.rs:426 reads FROM pairs\_owed. tests/pairs.rs:1 says the import leaves the pictures' pairs owed (`pairs_owed`), which names the table. No function is claimed, so the doc is not stale.                                                                                                                                                                                                                                                         |
| RV-0267 | low      | UnreadableFiles drives: doc says 'not stored', serde stores non-empty drives          | notice.rs:679-681 says drives are named "when the job has more than one; empty otherwise, and not stored". The attribute at notice.rs:685 (skip\_serializing\_if = Vec::is\_empty) does what the sentence says: an empty list is not stored and a non-empty one is. The wording is terse but accurate.                                                                                                                                                                                                  |
| RV-0286 | low      | Version doc cites a scratch helper path for the registry check                        | The finding says no defect was found. The cited tool exists: tools/test\_versions.py is present. The doc's pointer at versions.rs:7 is valid, and the path is a repo tool, not a scratch helper.                                                                                                                                                                                                                                                                                                        |
| RV-0414 | low      | Embedding row count used with two different images totals                             | The source of each count is given. OPEN\_ITEMS.md:45 names the embeddings file (eval\emb\_sscd\_fp16.npy, 187,806 rows). OPEN\_ITEMS.md:46 takes 187,808 from VERIFIER.md ("hours per run"). The doc does not leave either source unstated, and the two counts differ by 2 as the doc says.                                                                                                                                                                                                             |
| RV-0435 | low      | README points to an INSTALL.md that the snapshot's file listing does not show         | The README's link targets are "/blob/master/docs/INSTALL.md" (lines 527, 530). The file is at docs/INSTALL.md, not the top level, so the reference resolves. The top-level listing in the snapshot does not show it, which is what the finding describes as "either" case; the link settles it.                                                                                                                                                                                                         |
| RV-0438 | medium   | Ledger says shamangary list has no code; page links code                              | The ledger row (REFERENCES\_LEDGER.md:43) says the list has "No code." The list is a reading list and ships no code of its own. The page's GitHub links point to the cited papers' repositories (for example Relja/netvlad, tensorflow/models delf). Read as the list's own code, "No code" is correct; the finding reads it as a claim about the cited papers.                                                                                                                                         |
| RV-0460 | low      | Worker example uses a different open\_clip model string than the inference section    | The two open\_clip examples (line 596 "open\_clip:ViT-B-32/laion2b\_s34b\_b79k" and line 649 "open\_clip:ViT-B-32-quickgelu") sit in two different option lists, and both are valid example tags for their own sections. They are not contradictory defaults; each section gives its own example.                                                                                                                                                                                                       |
| RV-0462 | low      | MAE (ViT-L-16) rows in Table 1 and Table 2 are ambiguous against the text             | The two MAE (ViT-L-16) rows in Table 1 are told apart by their second column: the first has "-" (line 618) and the second has "ImageNet" (line 625). Table 2's 0.810 maps to the ImageNet row by that column, so the labels are not ambiguous once the column is read.                                                                                                                                                                                                                                  |
| RV-1196 | medium   | Ledger cites repo doc paths that do not exist at the stated location                  | docs/research/REFERENCES\_LEDGER.md has twelve papers/ links (for example :130, :133, :137). They are relative to docs/research/, and each of the twelve files exists under docs/research/papers/ (checked by name). The links resolve as written.                                                                                                                                                                                                                                                      |
| RV-1197 | low      | Same repo doc cited under two path prefixes in the ledger                             | The ledger uses only the papers/ prefix (12 links, all relative). It never writes docs/research/papers, so no doc is cited under two prefixes in it. The cited sites are a GitHub URL (:44) and one papers/ link (:133), which do not show the duplication.                                                                                                                                                                                                                                             |
| RV-1243 | medium   | Facet order said to be pinned by a test; no test reads ALL                            | The finding says no test reads ALL. crates/client/tests/facets.rs:3 imports ALL, and :8-9 assert `assert_eq!(ALL, [ListFacet::Types, ListFacet::Shapes, ...])`. The order is pinned by a test, as the doc at crates/client/src/facets.rs:3 says.                                                                                                                                                                                                                                                        |
| RV-1274 | low      | Dangling 'trace' doc and placement: MAX\_RESTARTS note; see other low findings        | crates/catalog/src/fixture/state.rs:240-241 has a closed parenthetical, "(The queue's own count, `Catalog::left_to_write`, ... comes.)". The parenthesis is balanced. The named function exists (crates/catalog/src/queue.rs:200), so the reference resolves.                                                                                                                                                                                                                                           |
| RV-1324 | low      | Cut tooltip and cut question word the 8-or-16 px cut rule differently                 | The finding's title claims the cut tooltip and the cut question word the 8-or-16 px rule differently, and its own rationale says it was verified consistent. The rule appears only in ui-crop-tooltip (crates/client/locales/en/ui.ftl:32: "move inward to the next 8 or 16 px block"). The cut tooltip (:34) has no such rule. crates/edit/src/crop.rs:5 gives the same 8-or-16 px rule as the crop tooltip. No inconsistency exists.                                                                  |
| RV-1338 | medium   | unreachable\_pub runs a cargo profile that is not defined                             | tools/modgraph/unreachable\_pub.py:34 uses `--profile check`. The Cargo.toml profiles are dev, release, release.build-override, dhat and relinc (:103-126), with no profile.check. Cargo nonetheless accepts the name: `cargo rustc -p pg-model --lib --profile check` ran ("Finished `dev` profile"). The built-in `check` profile resolves to dev, so the command runs.                                                                                                                               |

## Partial (1)

| ID      | Severity | Title | Needs                                                                                                                             | Reason                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
|---------|----------|-----------------------------------------------------------------------------------------------------------------------------------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|---|
| RV-0936 | low      | Pretrained timm and open\_clip weights load without a pinned hash | **Not fixed.** Torch-free `eval/weights.py`: per file repo/URL, revision, name, SHA-256; one fetch-and-verify (as SSCD). Load timm, open_clip (keeping the tag's preprocess config), kornia DISK/ALIKED/LightGlue and the SIFT1M tarball from verified local files. Take revisions/digests from the existing `$PG_ROOT\cache` that produced the figures. Test: every spec has a pin. **Files:** eval/weights.py, eval/models.py, eval/bench_semantic.py, eval/verify.py, eval/accel.py, eval/ann/run.py, eval/README.md, eval/test_benches.py **Evidence:** models.py:38-58 pins SSCD only; :157-182, bench_semantic.py:41, verify.py:151-164, accel.py:277, ann/run.py:236 fetch unpinned. timm 1.0.31 accepts `repo@revision`.                                                                 | eval/models.py:159 and :177 load timm and open\_clip pretrained weights with no hash check. SSCD is pinned with SHA-256 (models.py:39-56), as the finding says. The download formats for timm and open\_clip, which decide the risk, were not traced.                                                                                                                                                                                                                                                                                                                                   |

## Confirmed (26)

| ID      | Severity | Title | Needs                                                                                                                 |
|---------|----------|-----------------------------------------------------------------------------------------------------------------------|---|
| RV-0019 | low      | CI workflow keeps three diagnostics marked temporary | **Decide.** Remove the two remaining temporary diagnostics (the third, Process Monitor, went in 36175318)? Recommend: delete "Restored target (diagnostic)", "Cargo timings report (diagnostic)" and the `--timings` flags in `tools/lint.py` and `just test`, because both are labelled temporary and no doc records an open question; rejected: relabel as permanent (hand-listed crate names rot, nothing gates on it). Keep only if the rebuild they probe is unexplained; then record an end condition. **Files:** .github/workflows/ci.yml, tools/lint.py, Justfile **Evidence:** ci.yml:163-178 and 240-248; lint.py:21,39; Justfile:87. Cache fixes are already in ci.yml (build.rs key, content keys, cache-workspace-crates). CI logs were not read. **Shared:** tools.ci-diagnostics                                                                  |
| RV-0146 | low      | Test comment names a path that is not the one imported | **Decide.** Close the row, or keep it until someone supplies the cite? Recommend: close it, because the row has no site and searches of the current tree and of the validated commit find no instance. Rejected: keeping it open (nothing actionable) or editing a guessed comment. **Files:** docs/plans/CODEBASE_REVIEW_VALIDATION.md **Evidence:** comparing every `a::b` path in test, bench and example comments with that file's `use` lines gave no real mismatch (two false positives now, none at 75a9354c). The comparison cannot see a comment that names a differently named item.                                                                |
| RV-0317 | low      | Two tree-backed fake listings with the same shape | **Partly fixed.** Make one `scan::fake::TreeListing` (cfg test or `bench`): `BTreeMap` from folder units to entry list, root volume, refused mounts, before/after hooks (empty in benches). `SyntheticTree::new` becomes a generator returning it; the tests build it through their builder. Re-record the scan-walk instruction baseline. Rejected: two implementations of `Listing` "for different purposes"; hooks cost nothing when empty. **Files:** crates/scan/src/lib.rs, crates/scan/src/synthetic.rs, crates/scan/src/fake.rs (new), crates/bench/benches/ir/catalog.rs, docs/perf/baseline.json **Evidence:** scan/src/lib.rs:1487-1630 (`FakeListing`) and synthetic.rs:29-130 (`SyntheticTree`) implement the same trait over a tree.                                                                     |
| RV-0386 | low      | Line citations in plans drifted from the code | **Decide.** How should docs cite code, and which must stay true? Recommend: two declared classes. Live (READMEs, OPEN_ITEMS, docs/reference): cite path plus symbol or test name, no line numbers, every path exists, removed files as `rev:path`. Record (plans, reviews, ledgers, perf and webclient notes, as-built reference files): header with date and commit, never re-cited. Add `tools/check_doc_refs.py` (with a unit test) to `tools/lint.py`; it fails live-doc violations and unclassified docs. Cost: about 70 line cites (55 in OPEN_ITEMS) and 15 paths. Rejected: re-citing about 5,400 cites (drifts again); linting everything (500+ historical misses); date stamps without a lint. **Files:** tools/check_doc_refs.py, tools/test_check_doc_refs.py, tools/lint.py, tools/README.md, docs/**/*.md headers **Evidence:** measured: 5,442 `file:line` plus 423 bare `:N` cites (plans 4,431, webclient 993); 513 name no resolvable file, 49 pass end of file. Live set: 21 docs, 73 line cites, 77 missing paths (most in as-built files or the crates README old-path table, which needs an exemption block). **Shared:** docs.citation-rule                                                                         |
| RV-0528 | high     | files.id AUTOINCREMENT premise contradicted by baseline schema | **Decide.** Docs say `files.id` can be reused and plan a "migration 10" table rebuild. The baseline already declares AUTOINCREMENT on files, folders and roots. Recommend: keep it; delete the rebuild procedure and every "no AUTOINCREMENT" premise; drop "migration 10" altogether: before the first release every sync column, table and trigger is an edit to `baseline.sql` (the versions rule), so web writes are versioned from the first web release (replaces accepted O17 "after cutover"; becomes a real migration only if a release ships first). Rejected: dropping AUTOINCREMENT (a reused id shows another photo in replicas and thumbnail keys); keeping a post-cutover migration (second schema path, unversioned writes meanwhile). **Files:** docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md, docs/webclient/WEB_CLIENT_TECH_DECISIONS.md, docs/webclient/INCREMENTAL_SYNC.md, docs/webclient/WEB_CLIENT.md, docs/plans/DECODE_ONCE_PLAN.md **Evidence:** baseline.sql:206, 230, 235, 299; test `a_deleted_row_id_is_never_reissued` (schema.rs); rebuild.rs `carry_sequences`; versions.rs:5-12; stale at DESIGN:486, 941, 1051, 1368, RECONCILED:919, INCREMENTAL:81, DECODE_ONCE:901. **Shared:** docs.web-ids-baseline                                                        |
| RV-0529 | high     | Trigger citations point to schema.rs; triggers now live in baseline.sql | **Decide.** What stamps listing changes for sync? Recommend: one change feed in `baseline.sql`, shared by the desktop grid (BOUNDED_MEMORY_PLAN 7.1) and the web: triggers stamp `files.changed` for every column the grid and query SQL read (missing today: name, folder/mid, ext, created, kind; analysis taken, orientation, frames, duration_ms; duplicate status); `files_log` with removal and rename triggers; an epoch for bulk rewrites; insert statements keep stamping themselves; a behavioural schema test derives the read columns and fails on an unstamped write. Docs name triggers, never lines, and delete their own lists. Rejected: web-only `file_tombstones` (second log; acknowledged-seq retention grows without bound behind a sleeping device); a writer-side `touch()` (misses writers). **Files:** docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md, docs/webclient/WEB_CLIENT_TECH_DECISIONS.md, docs/webclient/INCREMENTAL_SYNC.md, docs/plans/BOUNDED_MEMORY_PLAN.md (later: crates/catalog/src/baseline.sql, schema.rs) **Evidence:** baseline.sql:313-492 has 30 triggers; no `files_added`/`files_changed`; ratings, file_writes, border_marks, analysis.error already stamped; about 80 `schema.rs:N` cites in webclient docs; BOUNDED_MEMORY_PLAN.md:1202-1209. **Shared:** docs.web-change-feed                                               |
| RV-0531 | high     | Thumbnail Cache-Control values differ across four docs | **Decide.** Docs give 7 days immutable, 1 year immutable, `no-cache`, and `no-store` for views. Recommend two classes, defined once in code: a 200 whose URL names its exact bytes (content-hash key, RV-0532) gets `private, max-age=31536000, immutable`; every other response (placeholder, 307, error, unhashed file, JSON) gets `no-store`. Ship web image routes only after stored hashes are honest (already the accepted sequence). Cost: a revoked device keeps already-cached images up to a year. Rejected: 7-day immutable on an mtime key (today's default: stale a week after a same-mtime replacement, then refetches everything); `no-cache`+ETag (round trip per cell; only a fallback if shipping before honest hashes); `public` (shared caches hold authenticated bytes); `no-store` views (re-decodes originals). **Files:** docs/webclient/WEB_CLIENT.md, docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md, docs/webclient/WEB_CLIENT_TECH_DECISIONS.md **Evidence:** WEB_CLIENT.md:320, 396; DESIGN:246 (views no-store), 601 (regions no-cache), 1342; RECONCILED:188 (O11), :19; TECH:253-267 (option D, honest hashes first). **Shared:** docs.web-image-urls                                                                |
| RV-0532 | high     | Thumbnail URL grammar has four variants | **Decide.** Which key names a thumbnail? Recommend: `/api/images/{catalog_id}/thumb/{THUMB_OUTPUT_VERSION}/{file_id}@{content}.{turns}/{height}`, `{content}` = truncated stored file BLAKE3; pending turns excluded (bytes do not depend on them; client rotates in CSS). Views share the shape and add `.{pending}`. Formatter and parser live once in shared Rust (beside `ImageRequest`); docs cite them. Requires write-path and external-change hashing first. The want list carries keys, still within 64 KiB for 512. Rejected: `@mtime.rotation` (misses same-mtime replacement); `t{THUMBS_VERSION}` in every current variant (that is retry semantics, not pixel bytes); one pending-inclusive key (refetches identical bytes per turn). **Files:** docs/webclient/WEB_CLIENT.md, docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md (later: crates/client/src/image.rs, crates/model/src/image.rs) **Evidence:** WEB_CLIENT.md:319 vs 396; DESIGN:601, 1169, 1342; RECONCILED:320, 988; versions.rs `THUMBS_VERSION` vs `THUMB_OUTPUT_VERSION`; model/src/image.rs `ImageKey`; writeback lib.rs:626 stores no hash after a pixel rewrite. **Shared:** docs.web-image-urls                                                                               |
| RV-0533 | high     | Image and view endpoint paths conflict | **Decide.** Four view route families exist. Recommend one: `GET /api/images/{catalog_id}/view/{VIEW_OUTPUT_VERSION}/{file_id}@{content}.{turns}.{pending}/` + `fit/{w}x{h}`, `tile/{col},{row}`, `region/{x},{y},{w},{h}/{pw}x{ph}`, region in integer shown-image pixels (one spelling per image). No query strings, no full-image route, stale key 409, out of bounds 400; video gets its own route when designed (415 here). Add the view version to the version registry. Rejected: `/api/files/{id}/view?w=&h=` and `/api/items/{id}/view?...` (unversioned or order-variant URLs cannot be immutable); `/api/files/{key}` (no catalog or output version); four-decimal fractions (needs a canonical-format rule); `/api/views` (saved views). **Files:** docs/webclient/WEB_CLIENT.md, docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md **Evidence:** WEB_CLIENT.md:398; DESIGN:601, 1353; RECONCILED:986-995; client/src/image.rs `view_path` prints shortest-form fractions. **Shared:** docs.web-image-urls                                                                                |
| RV-0559 | medium   | real\_size removed in WEB\_CLIENT but kept per device in later docs | **Decide.** Does "Real Size" (Z: open images at 1:1) survive? Recommend: yes, as an ordinary per-device preference beside row_height, default off, same code and Z meaning on every keyboard client; the 1:1 button stays a transient toggle; amend the governing doc's "real_size is removed" (open question O29). A phone pays for originals only if its user turns it on. Rejected: remove it (loses stepping through images at 1:1, which the desktop does today); desktop-only (needs a loopback-only setting route, a LAN 404, two meanings of Z and two hint strings); per user (one device's keypress costs every device). **Files:** docs/webclient/WEB_CLIENT.md, docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md **Evidence:** WEB_CLIENT.md:196 removed; DESIGN:572, 1045 per device/open; RECONCILED:212, 969; code keeps it: app/src/prefs.rs:35, qml/Viewer.qml:318-319, client/src/viewport.rs:196-197. **Shared:** docs.web-real-size                                                   |
| RV-0664 | low      | Misspelled folder name shown in UI and verifier docs | **Decide.** Rename the dataset folder to `similar_but_not_dups`? Recommend: yes. Owner renames it in the D: copy and the source; a one-off rewrite of path strings in each run's `files.txt`, CSVs, groups JSON and `pair_marks.json` (rows stay aligned); one constant `common.NEGATIVES_DIR`; the viewer receives the name from the server; `ground_truth` consumers fail if a labeled folder is absent. Rejected: code/doc rename only (silently empties the negative set); keeping the typo (cheap, stays in UI and docs). **Files:** eval/common.py, eval/viewer.py, eval/viewer.html, eval/verify.py, eval/README.md, docs/eval/{TEST_SET,MODELS,VERIFIER}.md **Evidence:** common.py:134; viewer.html:152, 155, 270, 284, 457 literals; precedent of in-place path patching TEST_SET.md:35-37.                                                                  |
| RV-0746 | medium   | Any non-NotFound read error quarantines the preferences file | **Decide.** Question: gallery.json exists but cannot be read (locked, permission, I/O). What does the run do? Recommend: never move or overwrite it; make "unread" a typed store state: defaults on screen, write-back forced off (the default is on, and the user's choice is unknown), saves refused and reported, next start reads it; quarantine only parse failures; separate notice wording. Rejected: today's move-aside (a transient lock loses settings; if the move fails the next save overwrites); refusing to start (preferences are not essential); running on plain defaults (writes into originals); retry-then-overwrite (same loss). **Files:** crates/app/src/store.rs, crates/app/src/prefs.rs, crates/model/src/notice.rs, crates/model/src/notice/golden.jsonl, crates/wording/src/notice.rs, crates/wording/locales/en/text.ftl **Evidence:** store.rs:64-65 quarantines every non-NotFound error; store.rs:128-131 continues if the move fails; prefs.rs:158 `write_back: true`; edit.rs:28-29 uses it; text.ftl:285 says "didn't parse".                                                          |
| RV-0779 | low      | Typed bound with a thousands separator reads as a decimal | **Decide.** Question: what does "1,234" typed in a bound mean? Recommend: refuse it (red field, bound unchanged) when a comma is followed by exactly three digits after a non-zero integer part; "1,5" and "0,125" stay decimals. Because the app prints thousands with commas but deliberately accepts a decimal comma, so either reading can be off by 1000. Rejected: read as 1234 (silently breaks comma-decimal typing); keep as is. **Files:** crates/client/src/input.rs **Evidence:** input.rs:15-18 replaces ',' with '.', test input.rs:145; wording/src/lib.rs:298-309 groups with ','.                                                             |
| RV-0870 | low      | FUSE and other server-inode file systems are not in the refused list | **Decide.** Should Linux accept any file system not on a deny list (today: FUSE sshfs/rclone, Ceph, AFS pass, though their inode numbers may change per mount and a dead server hangs the walk), or only known local ones? Recommend: an allow list, matching Windows (NTFS only) and "checks fail closed": ext2/3/4, btrfs, XFS, F2FS, bcachefs, ZFS, ntfs3, tmpfs, overlay, 9p (WSL), and `fuseblk` only when the device's file system is NTFS (ntfs-3g); others refused by name. Rejected: adding FUSE's magic to the deny list (blocks ntfs-3g, still misses unknown server file systems). **Files:** crates/platform/src/dir.rs, crates/scan/src/refusal.rs, crates/model/src/refusal.rs, crates/wording/locales/en/text.ftl **Evidence:** dir.rs:393-415 deny list; refusal.rs:111-112 "every other type is accepted"; SCAN_OPTIMIZATION_PLAN.md:822-823 (dead sshfs hangs readdir).                                                  |
| RV-0960 | low      | qrc resource file written with unescaped paths | **Partly fixed.** In the project's cxx-qt fork, XML-escape alias, path, prefix and language in `qrc.rs` (replacing `escape_default`, which is Rust escaping), with a unit test; bump both pinned revs and note it in vendor/README.md. In qmltest.py quote the alias with `quoteattr`. **Files:** Cargo.toml, Cargo.lock, vendor/README.md, tools/qmltest.py **Evidence:** fork rev ff48a9b, qt-build-utils/src/qrc.rs:46-60,129-139 writes the path raw; qmltest.py:78 leaves `f.name` unescaped. The fork is the project's own (Cargo.toml:154-155), so it is editable.                                                                        |
| RV-0967 | medium   | Bench thumbs slim copy drops the checkpoints table | **Not fixed.** `slim_cache` copies every table the source schema lists except `data`, so a new table cannot be forgotten; update the docstring. Add a unit test with a fixture holding rows in every table. Then remake the bench layouts with `--replace` and re-baseline the catalog benches (the pending check currently measures a never-checked cache). Keeps the `pgtools.register_catalog_functions` import unchanged; fix is in tools/ (coordinate). **Files:** tools/profiling/bench_data.py, tools/test_bench_data.py, perf baseline **Evidence:** bench_data.py:4, 93 copy five tables; thumbcache schema.rs:55-61 `checkpoints`; reader.rs:76-82 reads it, none meaning "look at the height whole".                                                                    |
| RV-1082 | high     | Thumbnail Cache-Control values differ across the webclient docs | **Decide.** Same question. Recommend: exact content-keyed image 200s `private, max-age=31536000, immutable`; everything else `no-store`; values defined once in code and cited by the docs; web image routes ship after honest hashes. Rejected: the 7-day immutable mtime-keyed default, `no-cache`+ETag, `public`, `no-store` views (reasons in RV-0531). **Files:** docs/webclient/WEB_CLIENT.md, docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md, docs/webclient/WEB_CLIENT_TECH_DECISIONS.md **Evidence:** DESIGN:246, 601, 683, 1169, 1342; RECONCILED:188, 326, 999. **Shared:** docs.web-image-urls                                                       |
| RV-1083 | high     | Thumbnail URL grammar has several incompatible key forms | **Decide.** Same question. Recommend `{file_id}@{content}.{turns}` for thumbnails and `.{pending}` added for views, under `/api/images/{catalog_id}/{thumb\|view}/{output version}/...`, one shared Rust formatter and parser. Rejected: mtime keys, `THUMBS_VERSION` as the pixel version, pending turns in the thumbnail key. **Files:** docs/webclient/WEB_CLIENT.md, docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md **Evidence:** WEB_CLIENT.md:319, 396; DESIGN:601, 687, 1169, 1342; RECONCILED:320, 988-991. **Shared:** docs.web-image-urls                                                              |
| RV-1084 | high     | Image and view endpoint paths conflict across the webclient docs | **Decide.** Same question. Recommend the single versioned `/api/images/{catalog_id}/view/...` family with `fit`, `tile` and integer-pixel `region`; no query strings or full-image route; video separate. Rejected: the `/api/files/{id}/view`, `/api/files/{key}` and `/api/items/{id}/view` families. **Files:** docs/webclient/WEB_CLIENT.md, docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md **Evidence:** WEB_CLIENT.md:398; DESIGN:601, 1353; RECONCILED:988-995. **Shared:** docs.web-image-urls                                                      |
| RV-1158 | high     | Trigger citations point at schema.rs; triggers live in baseline.sql | **Decide.** Same question. Recommend one change feed in `baseline.sql` (complete `changed` stamps, `files_log` for removals and renames, bulk epoch, behavioural coverage test) shared with the bounded-memory grid; docs cite trigger names only. Rejected: web-only tombstones with acknowledged-seq retention, writer-side `touch()`, per-document trigger lists. **Files:** docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md, docs/webclient/WEB_CLIENT_TECH_DECISIONS.md, docs/webclient/INCREMENTAL_SYNC.md, docs/plans/BOUNDED_MEMORY_PLAN.md **Evidence:** TECH:21 says files triggers are at schema.rs:754-818 and :110-112 names `files_added`, `files_failures_*`; real triggers are baseline.sql:464-492, named `files_pending_changed`, `file_failures_*`, `files_source_changed`. **Shared:** docs.web-change-feed                                                   |
| RV-1164 | high     | Real-size setting described as removed in one doc and kept per device in others | **Decide.** Same question. Recommend: keep it as an ordinary per-device preference for every client, default off, one Z meaning; amend "real_size is removed". Rejected: removal, desktop-only special route, per-user scope. **Files:** docs/webclient/WEB_CLIENT.md, docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md **Evidence:** WEB_CLIENT.md:196; DESIGN:18, 393, 572, 581; RECONCILED:212, 246, 783, 963-971. **Shared:** docs.web-real-size                                       |
| RV-1278 | medium   | GPU encoder thresholds: set after the run or pre-registered | **Decide.** What may the docs claim, and is a confirming run wanted? Recommend: replace "which was set after that run" with the provable record: the symmetric band was committed together with its result, labelled "set before the run" (unverifiable); the one-sided band was adopted after seeing q90, so test 6's PASS is post hoc. Confirm later on a new 300-image sample with criteria committed first, when the encoder is integrated. Owner may confirm the original timing from memory. Rejected: rerunning the same 300 (same numbers, cannot pre-register); keeping the unsupported clause. **Files:** docs/plans/GPU_BATCHED_ENCODER_PLAN.md, eval/jpeg-encoder/README.md **Evidence:** 83fbd5cd README "(set before the run)" and message "pre-registered", same commit's plan item 4 "set after the first run"; a646817b one-sided; 94c4dec0 added "set after that run". Untracked build/test6_run.txt holds only the one-sided run.                                                           |
| RV-1325 | low      | CI workflow keeps three diagnostics marked temporary | **Decide.** Same question as RV-0019: remove both remaining diagnostics and their `--timings` flags? Recommend: remove, because they are labelled temporary and nothing records an open investigation; rejected: keeping them relabelled as permanent. **Files:** .github/workflows/ci.yml, tools/lint.py, Justfile **Evidence:** ci.yml:163-178, 240-248. **Shared:** tools.ci-diagnostics                                                                  |
| RV-1406 | high     | Docs say files.id has no AUTOINCREMENT; the baseline declares it on roots, folders and files | **Decide.** Same question. Recommend: the code is right; delete the premise and the rebuild step, and make all sync schema pre-release edits to `baseline.sql` instead of a "migration 10". Rejected: removing AUTOINCREMENT (id reuse shows wrong photos); a post-cutover migration (second schema path before any release). **Files:** docs/webclient/WEB_CLIENT_DESIGN.md, docs/webclient/WEB_CLIENT_RECONCILED.md, docs/webclient/WEB_CLIENT_TECH_DECISIONS.md, docs/webclient/INCREMENTAL_SYNC.md, docs/plans/DECODE_ONCE_PLAN.md **Evidence:** baseline.sql:206, 230, 235; DESIGN:486, 941, 1051, 1368; RECONCILED:433, 919; INCREMENTAL:81; TECH:204. **Shared:** docs.web-ids-baseline                          |
| RV-1431 | low      | Stale file:line references in plan documents | **Decide.** Re-cite or date-stamp? Recommend: date-stamp. Every plan, review and ledger is a record with a date-and-commit header and is never re-cited; live docs (READMEs, OPEN_ITEMS, docs/reference) cite path plus symbol, and a lint in `tools/lint.py` rejects line numbers there and unclassified docs. Rejected: re-citing (5,442 cites, 49 already past end of file; most sit in dated reviews and drift again); stamps with no lint. **Files:** tools/check_doc_refs.py, tools/lint.py, docs/**/*.md headers **Evidence:** measured: SECURITY_FLOW_REVIEW 1,183 and UI_FLOW_REVIEW 686 line cites; OPEN_ITEMS 55 is the main live offender. **Shared:** docs.citation-rule                                                                          |
| RV-1432 | low      | Reference to a source path that does not exist | **Decide.** Which docs must have only real paths? Recommend: live docs only (READMEs, OPEN_ITEMS, docs/reference minus as-built files marked as records), enforced by a lint in `tools/lint.py`; removed files are written `rev:path`; external-repo paths are prefixed with the project name; the old-path table gets an exemption block. Records keep historical paths under their header. Rejected: fixing all 544 (rewrites history, and plans name files not yet made); no lint. **Files:** tools/check_doc_refs.py, tools/lint.py, crates/README.md, docs/reference/*.md, docs/plans/OPEN_ITEMS.md **Evidence:** measured: 544 of 4,573 folder-qualified cites miss (plans 442); live set 77 of 537, about 15 real after as-built files and the table are excluded. **Shared:** docs.citation-rule                                                                        |
