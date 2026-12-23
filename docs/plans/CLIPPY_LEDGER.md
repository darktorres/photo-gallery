# Clippy ledger: rules to enable

> Record: content as of commit `94c4dec0`, 2026-11-26.
> Later commits changed `tools/lint.py` (a655a828, 601fbbf4, 863b3550), split the desktop crate into area crates (1aa9ab10, 2026-12-05) and added `pg-sqlite`; where a line below describes the configuration, check it against the tree.

Tracks which clippy lints the workspace should enable, the code that each one would flag, and where each change stands.
Baseline recorded 2026-11-05 at commit `c988b9c`.

## Current configuration

- `Cargo.toml` `[workspace.lints.clippy]` enables `undocumented_unsafe_blocks` and the Phase 1 lints: `dbg_macro`,
  `todo`, `unimplemented`, `mem_forget`, `exit` and `panic` at deny; `allow_attributes` and `string_slice` at warn. The
  Phase 2 lints `print_stdout` and `print_stderr` are at deny, the Phase 3 lints `unwrap_used`, `expect_used` and
  `indexing_slicing` too, and the Phase 4 lints (`cast_lossless`, `cast_possible_truncation`, `cast_sign_loss`,
  `cast_possible_wrap`, `cast_precision_loss`, `as_conversions`) too. The Phase 5 lints are enabled as well, at the levels in the Phase 5 table (`[workspace.lints.rust]` and `[workspace.lints.clippy]`), and twelve of the sixteen Phase 6 lints, at deny.
- Each crate opts in with `[lints] workspace = true`. `vendor/` holds only a README now (no crates are copied there any more); the forks are git dependencies pinned by `rev` in the root `Cargo.toml`.
- `[workspace.lints.rust]` sets `unreachable_pub` at warn (Phase 12, `e1477ee`), `missing_docs` at warn (Phase 9 of the consistency program: every public item and field has a doc comment) and `unsafe_code` at deny (Phase 8 of the consistency program). The crates without unsafe code say `#![forbid(unsafe_code)]` at their root; an unsafe item carries `#[expect(unsafe_code, reason)]`. `UnsafePolicy` in `tools/test_ci_files.py` checks the forbid side (crates outside `UNSAFE_CRATES` forbid it, the unsafe crates do not, and the workspace denies `unsafe_code`); the `expect` on each unsafe item is left to the compiler's deny.
- `clippy.toml` bans `std::collections::HashMap`, `HashSet` and `RandomState` (`disallowed-types`), and `disallowed-methods` bans `std::time::SystemTime::now`, `std::env::temp_dir`, `pg_platform::names::rule_path_in` and `rule_path_of`, with the test allowances. `crates/wording/clippy.toml` is the one crate-level file: it repeats the root's test allowances and hash-collection bans, and adds bans on the wall clock, threads and file reads.
- `just lint` (`tools/lint.py`) runs `cargo clippy --workspace --all-targets --locked -- -D warnings`, then the
  same clippy command with `--locked` for each crate whose feature the workspace step does not turn on (`pg-gallery` `dhat-heap`,
  `pg-model` `specta`, `pg-app` `fault`, `pg-driver` `fault`, `pg-dbfile` and `pg-catalog` `instrumented`, `pg-desktop` `qt-thread-test`) and for `fuzz/Cargo.toml`. Every step passes `-D warnings`,
  so a lint at `warn` fails the gate.

## Baseline counts

Unique diagnostics from one run over the library and binary targets, with `#[cfg(test)]` code excluded. The run enabled
the candidate lints below on the command line (`-W`), so the counts are for those lints alone, not for the workspace as
configured.

| Lint                                                       | Hits        | Group       |
|------------------------------------------------------------|-------------|-------------|
| `as_conversions`                                           | 376         | restriction |
| `indexing_slicing`                                         | 264         | restriction |
| `unwrap_used`                                              | 135         | restriction |
| `expect_used`                                              | 31          | restriction |
| `cast_possible_truncation`                                 | 159         | pedantic    |
| `cast_possible_wrap`                                       | 71          | pedantic    |
| `cast_sign_loss`                                           | 52          | pedantic    |
| `cast_precision_loss`                                      | 48          | pedantic    |
| `cast_lossless`                                            | 35          | pedantic    |
| `string_slice`                                             | 16          | restriction |
| `print_stdout`                                             | 29          | restriction |
| `print_stderr`                                             | 29          | restriction |
| `panic`                                                    | 3           | restriction |
| `allow_attributes`                                         | 5           | restriction |
| `dbg_macro`, `todo`, `unimplemented`, `mem_forget`, `exit` | 0 to 1 each | restriction |
| `undocumented_unsafe_blocks`                               | 0           | restriction |

Style and documentation lints, not recommended: `use_self` (424), `must_use_candidate` (338), `missing_errors_doc` (190),
`too_long_first_doc_paragraph` (128), `missing_const_for_fn` (110), `doc_markdown` (87), `missing_panics_doc` (74).

Cheap style wins, with the hit counts the phase tables below give: `derive_partial_eq_without_eq` (10),
`redundant_closure_for_method_calls` (17), `float_cmp` (10), `semicolon_if_nothing_returned` (6),
`needless_pass_by_value` (5), `match_same_arms` (5).

Phases 5 to 14 group the remaining lints by the work each one needs: enable now, correct, decide, or leave off.

## Phase 5: enable lints with no hits

The lints with zero hits were enabled first (2026-12-21), and then the 45 lints with hits were enabled with their sites fixed; the fixes are listed below the table. Rustdoc lints (`rustdoc::all`) also have zero hits on Windows and WSL.

| Lint                                                            | Level | Hits | Work                                             | Status      |
|-----------------------------------------------------------------|-------|------|--------------------------------------------------|-------------|
| `allow_attributes_without_reason`                               | warn  | 2    | Catalog `keyset.rs`, `subtree.rs`: `expect` with a reason | enabled |
| `try_err`                                                       | deny  | 0    | none                                             | enabled     |
| `get_unwrap`                                                    | deny  | 7    | Test code only: `v.get(i).unwrap()` becomes `v[i]` | enabled |
| `unwrap_in_result`                                              | deny  | 224  | Test code only: a test returning `Result` uses `?`; an Option lookup uses `ok_or`; a poisoned lock in a function returning `Result` becomes an error (`map_err`), and in a test returning `()` stays `unwrap()` | enabled |
| `string_to_string`                                              | warn  | 0    | Not in toolchain (clippy 0.1.102): left out until the name is checked again | left out    |
| `rest_pat_in_fully_bound_structs`                               | warn  | 1    | `tree.rs:152`: remove `, ..`                     | enabled |
| `unneeded_field_pattern`                                        | warn  | 2    | `..` in place of wildcard fields (client `grid.rs`); wording `message.rs` keeps an `expect` (the macro matches each field by name with `_`; a `{ .. }` pattern on every variant trips `unnecessary_rest_pattern` and `unneeded_struct_pattern` on the unit variants, which the `-D warnings` gate rejects, and a `{ .. }` on the fields' group does not compile in the macro's repetition) | enabled |
| `unsafe_op_in_unsafe_fn`                                        | deny  | 0    | none                                             | enabled     |
| `single_use_lifetimes`                                          | warn  | 3    | Elide each lifetime used once (import, jobs, wording) | enabled |
| `redundant_lifetimes`                                           | warn  | 0    | none                                             | enabled     |
| `unnameable_types`                                              | warn  | 12   | Catalog: seven writers re-exported (public through `Tx`); app: `PrefSave` re-exported (`PrefStore::change` returns it); cxx-qt qenums: `expect` on each bridge's `mod` line, since the bridge macro rejects `expect` on the item | enabled |
| `impl_trait_redundant_captures`                                 | warn  | 0    | none                                             | enabled     |
| `trivial_casts`                                                 | warn  | 0    | none                                             | enabled     |
| `unused_import_braces`                                          | warn  | 0    | none                                             | enabled     |
| `unused_lifetimes`                                              | warn  | 0    | none                                             | enabled     |
| `macro_use_extern_crate`                                        | warn  | 0    | none                                             | enabled     |
| `meta_variable_misuse`                                          | warn  | 0    | none                                             | enabled     |
| `unused_macro_rules`                                            | warn  | 0    | none                                             | enabled     |
| `non_ascii_idents`                                              | warn  | 0    | none                                             | enabled     |
| clippy cargo group, except `multiple_crate_versions` (Phase 12) | warn  | 0    | none                                             | enabled     |
| the 161 names below                                             | deny  | see  | 123 with zero hits enabled first; the 38 with hits enabled after their fixes, listed below | enabled |

These 161 lints are not in the default set. All of them are enabled: 123 had zero hits on Windows and WSL, and the 38 with hits were enabled after their fixes (listed below). None is named
elsewhere in this ledger. `string_to_string` (in the rows above) and `large_stack_frames` are not in the toolchain's lint list, so they are left out. Enabling them is configuration only: each has zero sites, so the gate stays clean and the
change adds no churn. Enable them at `deny` in `[workspace.lints.clippy]` in one change. A `warn` stage does not fit the
gate: `just lint` runs clippy with `-D warnings` (see Current configuration), so a warn-level lint fails it. With zero
hits, `deny` passes the gate directly.

Before adding a name, check it against the toolchain's lint list (`cargo clippy -- -W help`). Some names in the
list are deprecated or renamed, and enabling those does nothing, so they are left out until they are checked.
Checked on 2026-12-21 against clippy 0.1.102 (rustc 1.102.0-nightly): every name in the Phase 5 rows is recognised except `string_to_string` and `large_stack_frames`, and the 161 names are recognised at the level the table gives (`deny`).

Status `enabled` means the change is in `Cargo.toml` and its sites are fixed. On 2026-12-21 the workspace clippy step (`cargo clippy --workspace --all-targets --locked -- -D warnings`) passed with every Phase 5 name enabled. On the same day the Linux container's clippy steps (the clippy entries of `tools/lint.py`, in `pg-dev`) passed after fixing the Linux-only sites they found in `pg-platform` and `pg-bench`, and the Windows gate passed again. Then `just lint` passed on Windows (every step of `tools/lint.py`, the Python, Markdown, boundary and QML checks included; its `cargo doc` step had caught one private doc link, now plain code). Then the redo of the workarounds (the `Chunks` `Arc` type, the `inline(always)` sites, the library tests' shared setup, one wording reason) passed the Windows workspace clippy step and `cargo fmt --check`; `just lint` was not run again after it. A later round, after an adversarial review of the uncommitted diff, restored the test-only checks it had weakened (a `#[cfg(test)]` gate on the catalog's read-failure seam, explicit errors for poisoned locks in functions that return `Result`, a precondition on a folder's creation) and reverted the `gather` and join changes to the `inline(always)` and `Arc<Vec<T>>` forms with reasons. The Windows workspace clippy step and `cargo fmt --check` passed after it, and the container's eight clippy steps passed after it. After that round, the Linux workspace tests passed in the container (3,009 tests, no failures), and `just lint` passed (exit 0). `fuzz-smoke` passed (every target 60 seconds, no crash), and the container's `cargo fmt --all --check` and the fuzz crate's check passed. A failure of `just check-linux` on one machine (exit 101) was not reproduced in the container. A row is `done` only after the whole gate passes (Method).

Lints with hits, and how each was fixed (the run before the fixes: 454 diagnostics over 45 lints, `--cap-lints=warn`, all targets; the 7 explicit rows above and 38 names in the list):

- `unwrap_in_result` 224 and `get_unwrap` 7: test code only (see the table). `definition_in_module_root` 36: items moved out of `mod.rs` into submodules, so each `mod.rs` only declares and re-exports (log pipeline, library and client test support, bench). The library tests' shared setup (`tests/common`) is one file per helper: each test binary includes the parts it uses by `#[path]` (`common/*_parts.rs`, `roots_location.rs`, and the like), so `dead_code` and `unused_imports` need no `expect`.
- `inline_always` 27: `#[inline(always)]` is kept, as at HEAD, with an `expect` and a reason at each site: 22 kernel parts in `dedup/join.rs`, 3 closure parts there, `codec/decode.rs` `gather` (unchanged, so not re-measured), and `pdq.rs` (measured). The join's 25 sites were measured on the working tree with callgrind (the `pg-bench` `ir` bench, `pairing::join`, run in `pg-dev` from the working tree; `just perf` builds HEAD, so it cannot measure a change that is not committed): with `inline(always)`, the sorted path (`all`) is 2,608,042,343 instructions and the few path is 101,367,847; with `#[inline]` at all 25 sites, `all` is 2,645,301,548 (+1.43%, outside the gate's ±1%) and `few` is 101,004,250 (−0.36%). So the attribute stays where the sorted path depends on it. The `#[cfg(not(test))]` no-op `fault` in `join.rs` is removed: its callers are test-only.
- `create_dir` 22: `create_dir_all` unless the failure is the case under test, which keeps `expect` (platform `testing.rs`, `names.rs`, spill scratch).
- `iter_on_single_items` 14: `std::iter::once`. `unnecessary_wraps` 12: the `Option`/`Result` dropped and the callers updated; the Windows sampler constructor cannot fail, so `Sampler::new` splits by `cfg` (no suppression).
- `rc_buffer` 10 hits: 7 sites keep `Arc<Vec<T>>`, each with an `expect` and a reason: where a chunk is changed in place or shrunk (`client/chunks.rs`: `Chunk`, `Found`, `push_shared`, `pop_chunk`; `refresh.rs` `heads`), because a `Vec` can shrink and an `Arc<[T]>` cannot; and where the `Vec` is moved back out of the `Arc` with no copy (`dedup/join.rs`: `SideSort::frozen` and `SortedTask::Second`, whose `thaw` uses `Arc::into_inner`). Earlier `Arc<[T]>` changes made `Chunks::pop` copy the last chunk on each call and made every freeze of the join copy its block headers; both were reverted. `platform/mounts/reader.rs` `last` is `Arc<[Listed]>`: the listing is built once, is only read, and is a short mount list, so its one copy is negligible.
- `manual_assert` 8: `assert!`. `cfg_not_test` 8: both builds, or `expect` with a reason for test-only seams (`coordinator.rs`, `pair.rs`).
- `same_name_method` 7: renamed (`StopIn::stopping_at`, `MountTable::path_rules`, `Inbox::post_notice`, `replace_kept`, `clear_resolved_by`, `check_now`, `rows_examined`).
- `needless_collect` 5: kept under `expect` where the collect starts threads before the first join (`workers.rs`, platform `testing.rs`, span `gauge.rs`).
- `unnecessary_rest_pattern` 4, `doc_paragraphs_missing_punctuation` 4, `needless_continue` 3, `format_collect` 3 (`fold` with `write!`), `doc_link_code` 3, `option_option` 3 (named enums), `equatable_if_let` 3 (`matches!`), `infinite_loop` 3 (`expect`: each runs for the life of the process; since `227ca736` the log's three thread loops return `!` instead, and one `expect` is left, in a test of `platform/audio.rs`), `large_stack_arrays` 3 (`vec!`), `unnecessary_safety_comment` 2, `elidable_lifetime_names` 2, `enum_glob_use` 2, `ref_option` 2 (`expect`: serde's `with` passes the field by reference), `ip_constant` 2, `cloned_instead_of_copied` 2.
- `unnameable_types` 12: catalog writers and the app's `PrefSave` re-exported (public API); cxx-qt qenum types: `expect` on each bridge's `mod` line (the bridge macro rejects `expect` on the item).
- `allow_attributes_without_reason` 2, `unneeded_field_pattern` 2, `single_use_lifetimes` 3, `rest_pat_in_fully_bound_structs` 1, `tuple_array_conversions` 1 (`From`), `inconsistent_struct_constructor` 1, `manual_let_else` 1, `iter_filter_is_ok` 1 (`filter_map`), `self_only_used_in_recursion` 1 (associated function), `manual_string_new` 1, `useless_let_if_seq` 1, `verbose_bit_mask` 1, `suspicious_xor_used_as_pow` 1 (the expression was right; now `^` with a comment), `filetype_is_file` 1 (`expect`: `is_file` excludes links and devices on purpose), `mutex_atomic` 1, `collection_is_never_read` 1, `suspicious_operation_groupings` 1.

Judged false positives and kept with an `expect` and a reason: `collection_is_never_read` (`thumbs/pending.rs`: `hash` reads every pair), `suspicious_operation_groupings` (`desktop-library/log_model.rs`: the two comparisons pair different fields on purpose).

alloc_instead_of_core as_pointer_underscore as_ptr_cast_mut as_underscore branches_sharing_code
cfg_not_test checked_conversions clear_with_drain cloned_instead_of_copied coerce_container_to_any
collection_is_never_read comparison_chain copy_iterator create_dir debug_assert_with_mut_call
default_union_representation definition_in_module_root disallowed_script_idents doc_broken_link
doc_comment_double_space_linebreaks doc_include_without_cfg doc_link_code doc_link_with_quotes
doc_paragraphs_missing_punctuation elidable_lifetime_names empty_drop empty_enum_variants_with_brackets empty_enums
empty_structs_with_brackets enum_glob_use equatable_if_let expl_impl_clone_on_copy explicit_deref_methods
explicit_into_iter_loop fallible_impl_from filetype_is_file filter_map_next flat_map_option fn_params_excessive_bools
fn_to_numeric_cast_any format_collect future_not_send ignore_without_reason implicit_clone implicit_hasher
imprecise_flops inconsistent_struct_constructor index_refutable_slice inefficient_to_string infinite_loop
inline_always inline_asm_x86_att_syntax inline_asm_x86_intel_syntax into_iter_without_iter invalid_upcast_comparisons
ip_constant iter_filter_is_ok iter_filter_is_some iter_not_returning_iterator iter_on_empty_collections
iter_on_single_items iter_over_hash_type iter_with_drain iter_without_into_iter large_digit_groups large_futures
large_include_file large_stack_arrays large_types_passed_by_value linkedlist
literal_string_with_formatting_args macro_use_imports manual_assert manual_bit_width manual_ilog2
manual_instant_elapsed manual_is_power_of_two manual_is_variant_and manual_let_else manual_string_new match_bool
match_wild_err_arm maybe_infinite_iter mismatching_type_param_order missing_fields_in_debug
mixed_read_write_in_expression mut_mut mutex_atomic mutex_integer needless_bitwise_bool
needless_collect needless_continue needless_raw_string_hashes needless_type_cast
no_effect_underscore_binding no_mangle_with_rust_abi non_std_lazy_statics non_zero_suggestions
option_as_ref_cloned option_option path_buf_push_overwrite pathbuf_init_then_push
pointer_format ptr_as_ptr ptr_cast_constness ptr_offset_by_literal pub_underscore_fields pub_without_shorthand
range_minus_one rc_buffer rc_mutex read_zero_byte_vec redundant_else redundant_test_prefix
ref_as_ptr ref_binding_to_reference ref_option ref_option_ref same_functions_in_if_condition same_length_and_capacity
same_name_method self_only_used_in_recursion set_contains_or_insert should_panic_without_expect
single_char_pattern single_option_map str_split_at_newline string_add_assign string_lit_chars_any
suspicious_operation_groupings suspicious_xor_used_as_pow trailing_empty_array trait_duplication_in_bounds
transmute_ptr_to_ptr transmute_undefined_repr trivial_regex tuple_array_conversions type_repetition_in_bounds
unicode_not_nfc uninhabited_references unnecessary_debug_formatting unnecessary_join unnecessary_literal_bound
unnecessary_rest_pattern unnecessary_safety_comment unnecessary_safety_doc unnecessary_struct_initialization
unnecessary_trailing_comma unnecessary_wraps unnested_or_patterns unsafe_derive_deserialize unused_async
unused_async_trait_impl unused_rounding used_underscore_items useless_let_if_seq verbose_bit_mask volatile_composites
while_float with_capacity_zero zero_sized_map_values

## Phase 6: correctness and panic-freedom

Each lint flags code that can hide an error or panic from a function that promises to return one. Warn first, then deny
once the sites are fixed.

| Lint                                        | Level | Before | Now: lib, bin | Now: tests | Work                                                                                                                                                                  | Status      |
|---------------------------------------------|-------|--------|---------------|------------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------|-------------|
| `let_underscore_must_use`                   | warn  | 137    | 0             | 7          | Each `let _ = fallible()` propagates with `?`, is handled, or is taken with `.ok()` and a comment that says why the error is ignored                                  | not started |
| `panic_in_result_fn`                        | deny  | 0      | 0             | 0          | Return `Err` where the function already returns `Result`; keep a panic only where the bound holds by construction, with an `expect` that says so                      | enabled     |
| `unreachable`                               | deny  | 3      | 3             | 1          | Return an error or restructure the match so the branch is not needed; an `expect` only where the branch is provably unreachable                                       | enabled     |
| `float_cmp`                                 | deny  | 12     | 4             | 2          | Review each exact `==` or `!=` on floats: keep it where the value is exact by construction (with an `expect` and a reason), compare with a tolerance, or compare bits | enabled     |
| `significant_drop_tightening`               | warn  | 68     | 77            | 23         | Drop the guard or lock before the work that does not need it                                                                                                          | not started |
| `significant_drop_in_scrutinee`             | deny  | 6      | 0             | 0          | Bind the value and release the guard before the `match` or `if let` body runs                                                                                         | enabled     |
| `map_err_ignore`                            | warn  | 56     | 65            | 20         | Keep the source error in the message or the error chain instead of discarding it with `\|_\|`                                                                         | not started |
| `redundant_clone`                           | deny  | 5      | 0             | 0          | Remove the clone where the original is not used afterwards                                                                                                            | enabled     |
| `or_fun_call`                               | deny  | 14     | 0             | 0          | `unwrap_or_else` or `ok_or_else` where the fallback does work                                                                                                         | enabled     |
| `unchecked_time_subtraction`                | deny  | 1      | 0             | 0          | `checked_sub` or `saturating_duration_since`                                                                                                                          | enabled     |
| `case_sensitive_file_extension_comparisons` | deny  | 2      | 0             | 0          | Compare `Path::extension`: exactly for a name the app writes itself, without case for a name that comes from outside                                                  | enabled     |
| `use_debug`                                 | deny  | 8      | 2             | 2          | `{:?}` only for debugging output, not user-facing text                                                                                                                | enabled     |
| `non_send_fields_in_send_ty`                | deny  | 3      | 3             | 0          | Confirm the `Send` impl, or drop it                                                                                                                                   | enabled     |
| `error_impl_error`                          | warn  | 21     | 21            | 0          | Rename the error type so it does not end in `Error` twice, or keep and allow with a reason                                                                            | not started |
| `lossy_float_literal`                       | deny  | 0      | 0             | 0          | Write the literal at full precision                                                                                                                                   | enabled     |
| `unused_results`                            | deny  | 814    | 0             | 0          | Bind or handle each non-`()` result; overlaps with `let_underscore_must_use` in this phase                                                                            | enabled     |

Status on 2026-12-22: the twelve `enabled` lints are in `Cargo.toml` at `deny`, and their sites are fixed in the tree,
test targets included, with no `expect` or `allow` for `panic_in_result_fn`, `lossy_float_literal` or `unused_results`.
They were enabled in `227ca736`. A review of that change then found many `unused_results` sites bent around the lint one
by one; `eb252e5b` moved them to shared forms (`pg_model::meter`, `containers` and `text`, among others) and fixed the
review's other findings. The whole gate passed on that code, on Windows and in the Linux container.

The four `not started` lints are not in `Cargo.toml`.

`Before` is the count from before the fixes, for lib and bin targets, from
`cargo clippy --workspace --lib --bins --message-format=json` with each candidate lint passed as `-W`; the sites in test
targets were not counted then, and were fixed in the same pass.

The two `Now` columns were measured on 2026-12-22 on the source of `3e47c087`, on Windows only, so Linux-only code is
not in them. Every lint was passed as `--force-warn`, which also reports a site under an `expect`, over the workspace,
each feature build of `tools/lint.py` and the fuzz crate, deduplicated by position. `Now: tests` is what `--all-targets`
adds to the lib and bin targets: unit and integration tests, benches, examples and the fuzz targets.

- For an `enabled` lint, `Now` counts the sites kept under an `expect` with a reason; no other site is left.
- All 7 of `let_underscore_must_use` are in the fuzz targets, which discard results on purpose.
- Of the 20 of `map_err_ignore`, 9 are in tests and 11 in benches and examples. All 23 of
  `significant_drop_tightening` are in tests.

The enabled lints went straight to `deny`, as Phase 5 did: `just lint` runs
with `-D warnings`, so a `warn` level would fail the gate the same way.

## Phase 7: unsafe code (decided)

`unsafe_code` flags every `unsafe` block, function and impl. The baseline run counted 472 lint hits (compiler diagnostics,
not source lines; the grep counts are in `VALUE_PROVENANCE_IDEAS.md` and `NIGHTLY_AND_BUILD_FLAGS_PLAN.md`). At the baseline (94c4dec0), 446 hits were in `desktop` (split into area crates in 1aa9ab10, 2026-12-05; `gallery.rs` no longer exists, and the `gallery` crate now forbids unsafe code),
spread over 23 hand-written files (`gallery.rs` and `shell.rs` hold 170 between them), 20 are in `platform`, and the
rest are in `gallery`, `trace` and `video`. The policy is recorded in the table below.

| Lint                            | Level | Before | Now: lib, bin | Now: tests | Work                                                                                                                                                                                                                                                                                                                                                                                                                                    | Status         |
|---------------------------------|-------|--------|---------------|------------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|----------------|
| `unsafe_code`                   | deny  | 472    | 1180          | 40         | Done. The workspace denies it; the 34 crate roots without `unsafe` say `#![forbid(unsafe_code)]` (`bench` has no lib or main root). The 12 crates with unsafe (`dbfile`, `dedup`, `desktop`, `desktop-gallery`, `desktop-library`, `desktop-media`, `desktop-search`, `desktop-shared`, `platform`, `sqlite`, `trace`, `video`) say `#[expect(unsafe_code, reason)]` on each item, or on the module when all of its unsafe is one FFI layer (`platform`, `video`'s `ffi`). Each area crate's cxx-qt bridge module carries its expect on its declaration (`desktop/src/lib.rs:9`, `desktop-gallery/src/lib.rs:7`, and the other bridge crates' `lib.rs:7-8`). `pg-sqlite` is the one crate-level expect: `#![expect(unsafe_code, ...)]` at the top of its `lib.rs`, since the whole crate is one FFI layer | done (Phase 8) |
| `borrow_as_ptr`                 | warn  | 8      | 69            | 3          | `ptr::from_ref` or `ptr::from_mut` instead of `&x as *const _`                                                                                                                                                                                                                                                                                                                                                                          | not started    |
| `multiple_unsafe_ops_per_block` | warn  | 58     | 149           | 6          | One operation per `unsafe` block, each with its own `// SAFETY:` line                                                                                                                                                                                                                                                                                                                                                                   | not started    |
| `cast_ptr_alignment`            | warn  | 1      | 5             | 0          | Read unaligned data with `read_unaligned`, or prove the alignment with a comment                                                                                                                                                                                                                                                                                                                                                        | not started    |

## Phase 8: mechanical style fixes

Mechanical changes with no behaviour change. Warn, then deny once the sites are fixed.

| Lint                                   | Level | Before | Now: lib, bin | Now: tests | Work                                                                                                                                 | Status      |
|----------------------------------------|-------|--------|---------------|------------|--------------------------------------------------------------------------------------------------------------------------------------|-------------|
| `str_to_string`                        | warn  | 95     | 316           | 280        | `"x".to_string()` becomes `"x".to_owned()`                                                                                           | not started |
| `clone_on_ref_ptr`                     | warn  | 31     | 108           | 225        | `Arc::clone(&x)` or `Rc::clone(&x)` instead of `x.clone()`                                                                           | not started |
| `redundant_closure_for_method_calls`   | warn  | 17     | 50            | 42         | Pass the method directly, such as `.map(str::len)`                                                                                   | not started |
| `derive_partial_eq_without_eq`         | warn  | 10     | 17            | 0          | Derive `Eq` alongside `PartialEq` where every field is `Eq`                                                                          | not started |
| `semicolon_if_nothing_returned`        | warn  | 6      | 8             | 3          | Add the `;` to a block that returns `()`                                                                                             | not started |
| `match_same_arms`                      | warn  | 5      | 36            | 2          | Merge arms that have the same body with `\|`                                                                                         | not started |
| `needless_pass_by_value`               | warn  | 5      | 41            | 6          | Take a reference where the value is not consumed                                                                                     | not started |
| `uninlined_format_args`                | warn  | 1      | 1             | 1          | `{name}` instead of `{}, name`                                                                                                       | not started |
| `needless_raw_strings`                 | warn  | 2      | 0             | 7          | Plain string where no escaping is needed                                                                                             | not started |
| `manual_midpoint`                      | warn  | 4      | 3             | 1          | `f64::midpoint` or the integer equivalent                                                                                            | not started |
| `unreadable_literal`                   | warn  | 8      | 2             | 6          | Digit separators in long numeric literals                                                                                            | not started |
| `explicit_iter_loop`                   | warn  | 2      | 2             | 2          | `for x in &v` instead of `for x in v.iter()`                                                                                         | not started |
| `if_not_else`                          | warn  | 2      | 2             | 0          | Invert the condition and swap the branches                                                                                           | not started |
| `items_after_statements`               | warn  | 9      | 8             | 20         | Move items to the top of the block                                                                                                   | not started |
| `assert_is_empty`                      | warn  | 18     | 0             | 171        | `assert!(v.is_empty())` gives a clearer failure message                                                                              | not started |
| `unnecessary_box_returns`              | warn  | 9      | 15            | 0          | Return the value, not a `Box`                                                                                                        | not started |
| `trivially_copy_pass_by_ref`           | warn  | 5      | 11            | 5          | Pass small `Copy` types by value                                                                                                     | not started |
| `bool_to_int_with_if`                  | warn  | 1      | 1             | 0          | `u8::from(cond)`                                                                                                                     | not started |
| `if_then_some_else_none`               | warn  | 1      | 3             | 0          | `then_some` or `then`                                                                                                                | not started |
| `manual_assert_eq`                     | warn  | 1      | 0             | 0          | `assert_eq!`                                                                                                                         | not started |
| `needless_pass_by_ref_mut`             | warn  | 1      | 5             | 2          | Take `&` where `&mut` is not needed                                                                                                  | not started |
| `unnecessary_semicolon`                | warn  | 1      | 0             | 0          | Remove the `;`                                                                                                                       | not started |
| `deref_by_slicing`                     | warn  | 25     | 18            | 51         | `&v[..]` becomes `v.as_slice()` or `v`                                                                                               | not started |
| `semicolon_outside_block`              | warn  | 13     | 62            | 74         | Move the `;` out of the block, or drop it where the value is `()`                                                                    | not started |
| `semicolon_inside_block`               | warn  | 8      | 10            | 1          | Move the `;` inside the block so the block is a statement                                                                            | not started |
| `assertions_on_result_states`          | warn  | 11     | 0             | 75         | Assert the value with `matches!` or `expect` in tests; the lint's own suggestion is `unwrap`, which `unwrap_used` bans outside tests | not started |
| `map_with_unused_argument_over_ranges` | warn  | 11     | 6             | 48         | `(0..n).map(\|_\| x)` becomes `std::iter::repeat_n(x, n)`                                                                            | not started |
| `shadow_same`                          | warn  | 10     | 52            | 11         | Remove the rebinding of a name to the value it already has                                                                           | not started |
| `return_and_then`                      | warn  | 8      | 16            | 2          | `.and_then(\|x\| Some(y))` becomes `.map(\|x\| y)`                                                                                   | not started |
| `decimal_literal_representation`       | warn  | 6      | 8             | 36         | Write the large literal in hex, as the lint asks                                                                                     | not started |
| `self_named_module_files`              | warn  | 5      | 29            | 2          | Rename `foo.rs` to `foo/mod.rs`; the module directory stays                                                                          | not started |
| `default_trait_access`                 | warn  | 5      | 2             | 3          | `Default::default()` becomes `Type::default()`                                                                                       | not started |
| `ignored_unit_patterns`                | warn  | 5      | 3             | 47         | `Ok(_)` becomes `Ok(())` where the value is `()`                                                                                     | not started |
| `else_if_without_else`                 | warn  | 4      | 12            | 6          | Add the final `else`, or restructure the chain                                                                                       | not started |
| `return_self_not_must_use`             | warn  | 3      | 29            | 0          | `#[must_use]` on the builder method that returns `Self`                                                                              | not started |
| `inline_modules`                       | warn  | 3      | 22            | 4          | Move the `mod name { }` body into its own file                                                                                       | not started |
| `separated_literal_suffix`             | warn  | 3      | 15            | 53         | `1u8` becomes `1_u8`                                                                                                                 | not started |
| `precedence_bits`                      | warn  | 2      | 1             | 6          | Parenthesise mixed shift and bit operations                                                                                          | not started |
| `string_add`                           | warn  | 2      | 2             | 1          | `a + &b` becomes `format!` or `push_str`                                                                                             | not started |
| `map_unwrap_or`                        | warn  | 2      | 0             | 7          | `.map(f).unwrap_or(d)` becomes `.map_or(d, f)`                                                                                       | not started |
| `range_plus_one`                       | warn  | 2      | 0             | 4          | `x..y + 1` becomes `x..=y`                                                                                                           | not started |
| `renamed_function_params`              | warn  | 2      | 9             | 1          | Use the parameter names the trait declares                                                                                           | not started |
| `verbose_file_reads`                   | warn  | 1      | 1             | 0          | Read the whole file with `std::fs::read` or `read_to_string`                                                                         | not started |
| `format_push_string`                   | warn  | 1      | 0             | 2          | `write!` into the `String` instead of `push_str(&format!(..))`                                                                       | not started |
| `needless_for_each`                    | warn  | 1      | 3             | 4          | A `for` loop instead of `for_each`                                                                                                   | not started |
| `ref_patterns`                         | warn  | 1      | 0             | 8          | Match on the reference, without `ref`                                                                                                | not started |
| `string_lit_as_bytes`                  | warn  | 1      | 0             | 3          | `"..".as_bytes()` becomes `b".."`                                                                                                    | not started |
| `unused_peekable`                      | warn  | 1      | 0             | 1          | Remove `peekable()` where the iterator never peeks                                                                                   | not started |
| `wildcard_imports`                     | warn  | 1      | 1             | 0          | Name the imported items                                                                                                              | not started |
| `duration_suboptimal_units`            | warn  | 1      | 0             | 0          | `from_secs(60)` becomes `from_mins(1)`                                                                                               | not started |
| `unused_result_ok`                     | warn  | 1      | 0             | 0          | Handle the error. Do not turn it into `.ok()` to discard it                                                                          | not started |
| `match_wildcard_for_single_variants`   | warn  | 1      | 2             | 5          | Name the variants in the match                                                                                                       | not started |
| `decimal_bitwise_operands`             | warn  | 1      | 0             | 3          | Write the literal in hex or binary                                                                                                   | not started |
| `redundant_type_annotations`           | warn  | 1      | 3             | 2          | Remove the annotation the compiler infers                                                                                            | not started |
| `stable_sort_primitive`                | warn  | 1      | 0             | 2          | `sort_unstable` for primitives, where equal values cannot be told apart                                                              | not started |
| `unnecessary_self_imports`             | warn  | 1      | 3             | 0          | Remove the `self` from the `use` list                                                                                                | not started |
| `assigning_clones`                     | warn  | 1      | 7             | 3          | `clone_from` instead of assigning a clone                                                                                            | not started |
| `used_underscore_binding`              | warn  | 1      | 5             | 1          | Remove the underscore, or stop using the binding                                                                                     | not started |

## Phase 9: arithmetic and floats (decided)

A change here can alter a result on overflow, rounding or a negative operand, so each site is checked, not swept. `integer_division` and `integer_division_remainder_used` ask the same question. In this table, Level is the level the lint takes once adopted, and the Work column agrees with it.

| Lint                              | Level | Before | Now: lib, bin | Now: tests | Work                                                                                                                                                                                            | Status         |
|-----------------------------------|-------|--------|---------------|------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|----------------|
| `integer_division`                | warn  | 87     | 126           | 138        | Adopt. Per site: `div_ceil` where rounding up is meant, `checked_div` where the divisor can be zero, `#[expect]` with a reason where truncation is the intent                                   | decided: adopt |
| `arithmetic_side_effects`         | deny  | 642    | 1316          | 748        | Adopt workspace-wide at `deny`, test code included. Checked arithmetic that propagates the error, or `saturating_*` for counters; wrapping only where the bits are the value                    | decided: adopt |
| `integer_division_remainder_used` | warn  | 175    | 171           | 321        | Adopt. Fires on unsigned `/` and `%` too (probe). `checked_div` and `checked_rem` where the divisor can be zero (a panic path); `div_euclid` and `rem_euclid` where the operand can be negative | decided: adopt |
| `suboptimal_flops`                | warn  | 19     | 7             | 11         | Adopt. `mul_add` at each site. The result can differ in the last bit; the golden-output and pixel tests decide whether a result moved, and any change is listed in the commit                   | decided: adopt |
| `modulo_arithmetic`               | warn  | 6      | 4             | 20         | Adopt. `rem_euclid` for timestamps and offsets; `#[expect]` with a reason where the operand is known non-negative                                                                               | decided: adopt |
| `float_cmp_const`                 | warn  | 1      | 0             | 2          | Adopt. Exact comparison only against a sentinel that is exact by construction, with `#[expect]` and a reason; a tolerance everywhere else                                                       | decided: adopt |

## Phase 10: public surface and binary parsing (decided)

These change the public surface or the parsing style. Each decision is recorded in the Status column.

| Lint                                | Level | Before | Now: lib, bin | Now: tests | Work                                                                                                                                                                          | Status               |
|-------------------------------------|-------|--------|---------------|------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|----------------------|
| `exhaustive_structs`                | warn  | 104    | 365           | 5          | Not adopted. Internal crates have no outside consumers, and `#[non_exhaustive]` blocks struct literals across crates                                                          | decided: not adopted |
| `exhaustive_enums`                  | warn  | 79     | 262           | 3          | Not adopted. `#[non_exhaustive]` forces `_` arms in other crates, which conflicts with `wildcard_enum_match_arm` (Phase 11)                                                   | decided: not adopted |
| `redundant_pub_crate`               | warn  | 66     | 701           | 222        | Not adopted. It conflicts with `unreachable_pub`, which is enabled workspace-wide (see Current configuration): `pub(crate)` for items not used outside their crate            | decided: not adopted |
| `pub_with_shorthand`                | warn  | 77     | 964           | 285        | Not adopted. The probe shows it fires on `pub(crate)` and `pub(super)` and prefers `pub(in path)`, which is less common. A style call                                         | decided: not adopted |
| `pub_use`                           | warn  | 31     | 133           | 1          | Not adopted. Re-exports are a deliberate facade                                                                                                                               | decided: not adopted |
| `unused_self`                       | warn  | 36     | 11            | 0          | Adopt. Remove the `self`, or make the method an associated function, and update the call sites                                                                                | decided: adopt       |
| `little_endian_bytes`               | warn  | 75     | 127           | 193        | Not adopted. The probe shows it fires on every `from_le_bytes` and `to_le_bytes`, the explicit form the policy requires; satisfying it would take an `#[expect]` at each site | decided: not adopted |
| `big_endian_bytes`                  | warn  | 40     | 52            | 58         | Not adopted, as `little_endian_bytes`. The probe shows it fires on `from_be_bytes`                                                                                            | decided: not adopted |
| `host_endian_bytes`                 | warn  | 13     | 12            | 9          | Adopt. The probe shows it fires on `from_ne_bytes`. Change each to explicit LE or BE; `#[expect]` with a reason only where the data never leaves the process                  | decided: adopt       |
| `module_name_repetitions`           | warn  | 20     | 75            | 0          | Adopt. Rename the items; the crates are internal, so the cost is churn                                                                                                        | decided: adopt       |
| `struct_field_names`                | warn  | 1      | 7             | 1          | Adopt. Rename the field                                                                                                                                                       | decided: adopt       |
| `partial_pub_fields`                | warn  | 3      | 6             | 0          | Adopt per site. Default to all private; public only where a struct is built by literal outside its module                                                                     | decided: adopt       |
| `field_scoped_visibility_modifiers` | warn  | 7      | 348           | 28         | Not adopted, as `pub_with_shorthand`                                                                                                                                          | decided: not adopted |

## Phase 11: code shape (decided)

How code is written: match arms, shadowing, function length and bool fields. Each decision is recorded in the Status column.

| Lint                           | Level | Before | Now: lib, bin | Now: tests | Work                                                                                                                    | Status               |
|--------------------------------|-------|--------|---------------|------------|-------------------------------------------------------------------------------------------------------------------------|----------------------|
| `wildcard_enum_match_arm`      | warn  | 27     | 89            | 21         | Adopt. Name every variant in a match; a new variant then breaks the build                                               | decided: adopt       |
| `shadow_reuse`                 | warn  | 265    | 904           | 400        | Not adopted. Rebinding to a derived value is idiomatic Rust, and the lint would rename every such value for no gain     | decided: not adopted |
| `too_many_lines`               | warn  | 7      | 31            | 18         | Adopt. Split the functions; `#[expect]` with a reason only where a dispatch match is clearer whole                      | decided: adopt       |
| `cognitive_complexity`         | warn  | 5      | 6             | 4          | Adopt. Split the functions; the same rule as `too_many_lines`                                                           | decided: adopt       |
| `struct_excessive_bools`       | warn  | 4      | 21            | 1          | Adopt per site. An enum where the states are exclusive; `#[expect]` with a reason where the flags are independent       | decided: adopt       |
| `missing_asserts_for_indexing` | warn  | 4      | 0             | 44         | Adopt. Fix by restructuring (`get`, `let else`, a slice pattern), not by adding an `assert!`, which is a new panic path | decided: adopt       |

## Phase 12: derives, dependencies, dead code and visibility

Removing an item or a dependency can break a build that relies on it, so each row names what to check.

| Lint                              | Level | Before | Now: lib, bin | Now: tests | Work                                                                                                                                                                         | Status         |
|-----------------------------------|-------|--------|---------------|------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|----------------|
| `missing_debug_implementations`   | warn  | 91     | 274           | 4          | `#[derive(Debug)]` where every field implements `Debug`; a manual impl for a type that holds a handle or a secret                                                            | not started    |
| `missing_copy_implementations`    | warn  | 19     | 59            | 1          | `#[derive(Clone, Copy)]` on small types that have no heap data                                                                                                               | not started    |
| `variant_size_differences`        | warn  | 4      | 10            | 0          | Box the large variant, or split the enum, where one variant dwarfs the rest                                                                                                  | not started    |
| `unused_crate_dependencies`       | warn  | 27     | 0             | 0          | Remove the dependency from the crate's `Cargo.toml`; check the feature flags it enabled                                                                                      | not started    |
| `elided_lifetimes_in_paths`       | warn  | 42     | 72            | 10         | Write `Foo<'_>` in signatures where a lifetime is elided                                                                                                                     | not started    |
| `let_underscore_drop`             | warn  | 49     | 3             | 5          | Name the value and drop it explicitly with `drop(x)`, or let it go out of scope                                                                                              | not started    |
| `clippy::multiple_crate_versions` | warn  | 3      | 6             | 0          | Align the two versions in `Cargo.toml`, or record why both are needed                                                                                                        | not started    |
| `dead_code_pub_in_binary`         | warn  | 284    | 0             | 843        | Remove the item, or make it private if only the binary uses it. The largest counts before were in `model` (58) and `client` (49)                                             | not started    |
| `redundant_imports`               | warn  | 7      | 45            | 53         | Remove the import that the prelude or an earlier `use` already provides                                                                                                      | not started    |
| `naive_bytecount`                 | warn  | 1      | 1             | 0          | Adopt. Use `memchr::memchr_iter(..).count()` if the crate already depends on `memchr`; otherwise keep the loop with `#[expect]` and a reason. No new dependency for one site | decided: adopt |

Four of the `Now` counts need care:

- `unused_crate_dependencies`: this cargo takes the lint over for its own `cargo::unused_dependencies` and prints
  nothing under the old name. The 0 is from cargo's lint, which is on by default, in a workspace clippy run.
- `dead_code_pub_in_binary`: a unit test build is a binary too, so the lint flags each public item of a library that its
  own tests do not use. The 843 are of that kind; no real binary has a hit.
- `redundant_imports`: the 45 are all in `pg-model` and only in its `specta` build. The build without the feature is
  `no_std` and needs those imports.
- `clippy::multiple_crate_versions`: one per dependency with two versions: `syn`, `thiserror`, `thiserror-impl`,
  `weezl`, `windows-link` and `windows-sys`. `Cargo.toml` allows the lint.

Not measured: eight names in the rustc list were not recognised by the compiler cargo used, so they have no hit count:
`deprecated_llvm_intrinsic`, `implicit_provenance_casts`, `multiple_supertrait_upcastable`, `must_not_suspend`,
`non_exhaustive_omitted_patterns`, `resolving_to_items_shadowing_supertrait_items`, `shadowing_supertrait_items` and
`unqualified_local_imports`. Check them against the toolchain before adding any of them to a phase.

## Phase 13: disallowed methods, types and macros (decided)

`disallowed_methods`, `disallowed_types` and `disallowed_macros` ban specific calls in specific crates, configured in
`clippy.toml`. They enforce a boundary rather than a style. Each decision is recorded in the Status column.

| Lint                 | Level | Before      | Now: lib, bin | Now: tests | Work                                                                                                                                                                                                                                                                             | Status               |
|----------------------|-------|-------------|---------------|------------|----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|----------------------|
| `disallowed_methods` | deny  | not counted | 6             | 3          | 2026-12-18: superseded by the root `clippy.toml` (its `SystemTime::now` ban, lines 26-31, applies workspace-wide). No `crates/model/clippy.toml` exists, and `tools/test_ci_files.py:335-341` asserts `wording` is the only crate-level file. The `std::fs` ban is dropped: `pg-model` is `no_std` (`crates/model/src/lib.rs:23-25`) and makes no `std::fs` calls. Original text: adopt at `deny` in `crates/model/clippy.toml`, banning `SystemTime::now` and `std::fs`, since the library docs describe `model` as pure and WASM-safe                                                | superseded (2026-12-18) |
| `disallowed_types`   | deny  | not counted | 8             | 23         | Adopt at `deny` workspace-wide, banning `std::process::Command`. Each place that spawns a process (`pg-exiftool`, `video`'s build script, `pg-platform`'s process, drive, file, sampler, testing and mount code, `pg-testkit`'s holder, `pg-library`'s runner, and several tests) takes `#[expect(clippy::disallowed_types, reason = "...")]`. Crates with their own `clippy.toml` repeat the ban | decided: adopt       |
| `disallowed_macros`  | warn  | not counted | 0             | 0          | Not adopted. `print_stdout` and `print_stderr` already deny the same macros                                                                                                                                                                                                      | decided: not adopted |

The `disallowed_methods` sites are the calls kept under an `expect` with the root `clippy.toml`. The `disallowed_types`
count is of the planned ban: it was measured with `std::process::Command` added to a copy of the root `clippy.toml`,
and all 31 sites are uses of it. No macro is configured, so `disallowed_macros` has nothing to report.

## Phase 14: not recommended

Recorded so the decision is visible. None of these is planned. Each row says why the lint is excluded, and a lint moves
here only with a decision recorded in the Work column.

| Lint                             | Level            | Before | Now: lib, bin | Now: tests | Work                                                                                                      | Status         |
|----------------------------------|------------------|--------|---------------|------------|-----------------------------------------------------------------------------------------------------------|----------------|
| `float_arithmetic`               | none             | 195    | 331           | 185        | Flags every float operation, which is the point of a graphics pipeline; excluded                          | not planned    |
| `shadow_unrelated`               | none             | 126    | 157           | 607        | Flags rebinding a name to an unrelated value; common and readable in this code; excluded                  | not planned    |
| `multiple_inherent_impl`         | none             | 32     | 109           | 1          | Flags splitting one type's methods across impl blocks, which the code does on purpose by module; excluded | not planned    |
| `missing_assert_message`         | none             | 11     | 11            | 4          | Asks for a message on every test assertion; low value for the cost; excluded                              | not planned    |
| `use_self`                       | none             | 424    | 2244          | 72         | Rewrites type names to `Self`; churn without a correctness gain; excluded                                 | not planned    |
| `must_use_candidate`             | none             | 338    | 1050          | 17         | Asks for `#[must_use]` on many functions; excluded until an API needs it                                  | not planned    |
| `missing_errors_doc`             | none             | 190    | 659           | 87         | Requires an `# Errors` section on every fallible public function; documentation debt; excluded            | not planned    |
| `too_long_first_doc_paragraph`   | none             | 128    | 705           | 35         | Doc-comment layout only; excluded                                                                         | not planned    |
| `missing_const_for_fn`           | none             | 110    | 501           | 24         | Asks for `const` on functions that could be const; churn; excluded                                        | not planned    |
| `doc_markdown`                   | none             | 87     | 406           | 53         | Wants identifiers in backticks in doc comments; excluded                                                  | not planned    |
| `missing_panics_doc`             | none             | 74     | 9             | 3          | Requires a `# Panics` section; documentation debt; excluded                                               | not planned    |
| `implicit_return`                | none             | 3166   | 10973         | 6023       | Requires an explicit `return` on every tail expression; excluded                                          | not planned    |
| `question_mark_used`             | none             | 1426   | 4795          | 2371       | Flags `?`, which is the idiom; excluded                                                                   | not planned    |
| `min_ident_chars`                | none             | 2044   | 3288          | 4250       | Flags short names, which the code uses for indexes and coordinates; excluded                              | not planned    |
| `arbitrary_source_item_ordering` | none             | 1119   | 4517          | 436        | Enforces an item order no one follows; excluded                                                           | not planned    |
| `absolute_paths`                 | none             | 763    | 2410          | 3257       | Requires `use` for every path; excluded                                                                   | not planned    |
| `default_numeric_fallback`       | none             | 487    | 386           | 1407       | Requires annotated literal types; excluded                                                                | not planned    |
| `single_call_fn`                 | none             | 368    | 1100          | 281        | Flags helper functions with one caller; those helpers name steps; excluded                                | not planned    |
| `missing_docs`                   | warn (workspace) | 764    | 1             | 8          | Every public item and field documented; `just lint` makes it fatal (AD-004)                               | done (Phase 9) |
| `missing_docs_in_private_items`  | none             | 812    | 2641          | 264        | Documentation debt on private items; excluded                                                             | not planned    |
| `missing_inline_in_public_items` | none             | 797    | 3022          | 118        | Asks for `#[inline]` on public functions; excluded                                                        | not planned    |
| `std_instead_of_core`            | none             | 167    | 726           | 393        | Prefers `core` paths; excluded                                                                            | not planned    |
| `std_instead_of_alloc`           | none             | 45     | 227           | 109        | Prefers `alloc` paths; excluded                                                                           | not planned    |
| `pattern_type_mismatch`          | none             | 146    | 564           | 396        | Requires explicit reference patterns; excluded                                                            | not planned    |
| `non_ascii_literal`              | none             | 115    | 24            | 231        | Flags non-ASCII text, which the UI strings use; excluded                                                  | not planned    |
| `unseparated_literal_suffix`     | none             | 139    | 199           | 473        | Numeric suffix style; excluded                                                                            | not planned    |
| `unused_trait_names`             | none             | 80     | 242           | 90         | Requires `as _` for trait imports; excluded                                                               | not planned    |
| `tests_outside_test_module`      | none             | 55     | 0             | 286        | Requires tests in a `mod tests`; the integration tests are separate by design; excluded                   | not planned    |
| `let_underscore_untyped`         | none             | 71     | 1             | 19         | Requires a type on `let _`; excluded                                                                      | not planned    |
| `rest_pattern_accessible_field`  | none             | 69     | 222           | 231        | Requires naming every field in a pattern; excluded                                                        | not planned    |
| `inline_trait_bounds`            | none             | 51     | 163           | 20         | Trait-bound layout; excluded                                                                              | not planned    |
| `impl_trait_in_params`           | none             | 31     | 129           | 1          | Argument-position `impl Trait` style; excluded                                                            | not planned    |
| `single_char_lifetime_names`     | none             | 32     | 234           | 28         | Lifetime naming; excluded                                                                                 | not planned    |
| `many_single_char_names`         | none             | 28     | 130           | 50         | Flags short names in one scope; excluded with `min_ident_chars`                                           | not planned    |
| `similar_names`                  | none             | 16     | 47            | 38         | Flags similar names; excluded                                                                             | not planned    |
| `option_if_let_else`             | none             | 18     | 108           | 10         | Prefers `map_or` over `if let`; excluded                                                                  | not planned    |
| `single_match_else`              | none             | 10     | 52            | 5          | Prefers `if let` over a two-arm `match`; excluded                                                         | not planned    |
| `missing_trait_methods`          | none             | 12     | 75            | 25         | Requires every provided trait method to be listed; excluded                                               | not planned    |

The whole restriction group is not enabled. Clippy's `blanket_clippy_restriction_lints` lint warns against enabling it,
and each lint is enabled on its own merits.

`missing_docs` has 1 site in code that the bridge macro generates, and 8 in the fuzz crate, which does not turn the lint
on.

Of the `Before` counts, the first four are from a later tree than the baseline. The seven baseline counts above (`use_self` through `missing_panics_doc`) are not the last seven rows; the source of the rows after them is not stated.

## Test code

Test code is excluded from the baseline and `Before` counts, and has its own column in the `Now` counts. The panic-family lints are allowed there through `clippy.toml` (done: lines 2–8 of the root file):

```toml
allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-indexing-slicing-in-tests = true
allow-panic-in-tests = true
allow-print-in-tests = true
```

## Method

- Linux-only code (`#[cfg(target_os = "linux")]`, and the bench `ir/linux.rs`, which `ir.rs` includes on Linux) is not
  compiled by the Windows gate. Check it in the container (`just check-linux`), with the Linux CI job's commands.
- Counts come from `cargo clippy --workspace --lib --bins --message-format=json` with the candidate lints passed as
  `-W`. Diagnostics are deduplicated by lint, file, line and message.
- The `Now` columns of phases 7 to 14 were measured on 2026-12-22 on the source of `3e47c087`, as those of Phase 6 were:
  on Windows only, with `--force-warn`, over the workspace, each feature build of `tools/lint.py` and the fuzz crate,
  deduplicated by position. A site inside a macro counts once, at the macro's call. The FFmpeg bindings that `pg-video`
  generates are left out. `Before` holds the earlier counts, which leave out test code.
- A lint is done when it is enabled at its level in `Cargo.toml` and `just lint` passes.
