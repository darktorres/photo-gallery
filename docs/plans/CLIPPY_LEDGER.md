# Clippy: lints still to enable

> Record: content as of commit `26a39a84`, 2026-12-25.

Which further lints the workspace gets, and what each needs. What is on already stands in `Cargo.toml` (`[workspace.lints]`) and `clippy.toml`, with its reasons. This work runs beside the roadmap's stages, phase by phase.

**How a lint is enabled.** All its sites are fixed first, tests included. Then it goes into `Cargo.toml` at `deny`: `just lint` runs with `-D warnings`, so a `warn` would fail it the same way. A deliberate site gets `#[expect(.., reason)]`. It is done when
`just lint` passes on Windows and `just check-linux` in the container, since code for Linux alone is not compiled on Windows. Before a name is added, it is checked against `cargo clippy -- -W help`: an old or renamed name does nothing.

**The counts** are from 2026-12-22, on Windows, with `--force-warn` over the workspace, every feature build of `tools/lint.py` and the fuzz crate. "Code" is libraries and programs, "Tests" is what tests, benches, examples and fuzz targets add. A site inside a
macro counts once.

A sweep skips code that an open stage of the roadmap is about to replace.

## Phase 6: hidden errors

| Lint | Code | Tests | Work |
|---|---|---|---|
| `let_underscore_must_use` | 0 | 7 | Pass the error on, handle it, or take it with `.ok()` and a comment. The 7 are fuzz targets, which discard results on purpose |
| `significant_drop_tightening` | 77 | 23 | Release a guard or a lock before the work that doesn't need it |
| `map_err_ignore` | 65 | 20 | Keep the source error in the message or the chain |
| `error_impl_error` | 21 | 0 | An error type's name doesn't end in `Error` twice, or an `expect` says why |

## Phase 7: unsafe code

| Lint | Code | Tests | Work |
|---|---|---|---|
| `borrow_as_ptr` | 69 | 3 | `ptr::from_ref`, `ptr::from_mut` |
| `multiple_unsafe_ops_per_block` | 149 | 6 | One operation in each `unsafe` block, each with its own `// SAFETY:` |
| `cast_ptr_alignment` | 5 | 0 | `read_unaligned`, or a comment that proves the alignment |

## Phase 8: style, without a change of behaviour

| Lint | Code | Tests | Work |
|---|---|---|---|
| `str_to_string` | 316 | 280 | `.to_owned()` |
| `clone_on_ref_ptr` | 108 | 225 | `Arc::clone(&x)` |
| `semicolon_outside_block` | 62 | 74 | Move the `;` |
| `semicolon_inside_block` | 10 | 1 | Move the `;` |
| `shadow_same` | 52 | 11 | Remove the new binding of the same value |
| `redundant_closure_for_method_calls` | 50 | 42 | `.map(str::len)` |
| `needless_pass_by_value` | 41 | 6 | Take a reference |
| `match_same_arms` | 36 | 2 | Join the arms |
| `self_named_module_files` | 29 | 2 | `foo/mod.rs` in place of `foo.rs` with a folder. To decide: this form, or the other one, which `mod_module_files` holds |
| `return_self_not_must_use` | 29 | 0 | `#[must_use]` on builder methods |
| `inline_modules` | 22 | 4 | Give the module a file |
| `deref_by_slicing` | 18 | 51 | `.as_slice()` or the value itself |
| `derive_partial_eq_without_eq` | 17 | 0 | Derive `Eq` too |
| `return_and_then` | 16 | 2 | `.map(..)` |
| `separated_literal_suffix` | 15 | 53 | `1_u8` |
| `unnecessary_box_returns` | 15 | 0 | Return the value |
| `else_if_without_else` | 12 | 6 | Add the last `else`, or change the chain |
| `trivially_copy_pass_by_ref` | 11 | 5 | Pass by value |
| `renamed_function_params` | 9 | 1 | The trait's names |
| `items_after_statements` | 8 | 20 | Items first |
| `decimal_literal_representation` | 8 | 36 | Hex |
| `semicolon_if_nothing_returned` | 8 | 3 | Add the `;` |
| `assigning_clones` | 7 | 3 | `clone_from` |
| `map_with_unused_argument_over_ranges` | 6 | 48 | `repeat_n` |
| `needless_pass_by_ref_mut` | 5 | 2 | `&` |
| `used_underscore_binding` | 5 | 1 | Name it, or don't use it |
| `ignored_unit_patterns` | 3 | 47 | `Ok(())` |
| `needless_for_each` | 3 | 4 | A `for` loop |
| `redundant_type_annotations` | 3 | 2 | Remove them |
| `if_then_some_else_none` | 3 | 0 | `then_some`, `then` |
| `manual_midpoint` | 3 | 1 | `midpoint` |
| `unnecessary_self_imports` | 3 | 0 | Remove `self` |
| `match_wildcard_for_single_variants` | 2 | 5 | Name the variants |
| `unreadable_literal` | 2 | 6 | Separators |
| `explicit_iter_loop` | 2 | 2 | `for x in &v` |
| `default_trait_access` | 2 | 3 | `Type::default()` |
| `if_not_else` | 2 | 0 | Swap the branches |
| `string_add` | 2 | 1 | `format!`, `push_str` |
| `uninlined_format_args` | 1 | 1 | `{name}` |
| `precedence_bits` | 1 | 6 | Brackets |
| `bool_to_int_with_if`, `verbose_file_reads`, `wildcard_imports` | 1 each | 0 | As their names say |
| `assert_is_empty` | 0 | 171 | Clearer when it fails |
| `assertions_on_result_states` | 0 | 75 | `matches!`, or `expect` in tests |
| `ref_patterns` | 0 | 8 | No `ref` |
| `needless_raw_strings`, `map_unwrap_or` | 0 | 7 each | As their names say |
| `range_plus_one` | 0 | 4 | `x..=y` |
| `string_lit_as_bytes`, `decimal_bitwise_operands` | 0 | 3 each | As their names say |
| `format_push_string`, `stable_sort_primitive` | 0 | 2 each | As their names say |
| `unused_peekable` | 0 | 1 | As its name says |
| `manual_assert_eq`, `unnecessary_semicolon`, `duration_suboptimal_units`, `unused_result_ok` | 0 | 0 | Nothing to fix |

## Phase 9: arithmetic

A change here can alter a result, so each site is looked at. The tests with golden outputs and pixels tell whether one moved, and the commit lists what did.

| Lint | Code | Tests | Work |
|---|---|---|---|
| `arithmetic_side_effects` | 1316 | 748 | Checked arithmetic that passes the error on, `saturating_*` for counters; wrapping only where the bits are the value |
| `integer_division_remainder_used` | 171 | 321 | `checked_div` and `checked_rem` where the divisor can be zero, `div_euclid` and `rem_euclid` where a value can be negative |
| `integer_division` | 126 | 138 | `div_ceil` where rounding up is meant; an `expect` where cutting off is |
| `suboptimal_flops` | 7 | 11 | `mul_add` |
| `modulo_arithmetic` | 4 | 20 | `rem_euclid` for times and offsets |
| `float_cmp_const` | 0 | 2 | Exact only against a value that is exact by its making |

## Phase 10: names and visibility

| Lint | Code | Tests | Work |
|---|---|---|---|
| `module_name_repetitions` | 75 | 0 | Rename |
| `host_endian_bytes` | 12 | 9 | Name the order of the bytes; an `expect` only where the data never leaves the process |
| `unused_self` | 11 | 0 | Remove `self` |
| `struct_field_names` | 7 | 1 | Rename |
| `partial_pub_fields` | 6 | 0 | All private, or public where a struct is built from outside its module |

## Phase 11: the shape of code

| Lint | Code | Tests | Work |
|---|---|---|---|
| `wildcard_enum_match_arm` | 89 | 21 | Name every variant, so that a new one breaks the build |
| `too_many_lines` | 31 | 18 | Split; an `expect` only where one match reads better whole |
| `struct_excessive_bools` | 21 | 1 | An enum where the states exclude each other |
| `cognitive_complexity` | 6 | 4 | Split |
| `missing_asserts_for_indexing` | 0 | 44 | `get`, `let else` or a slice pattern, not an `assert!`, which is one more panic |

## Phase 12: derives, dependencies, dead code

| Lint | Code | Tests | Work |
|---|---|---|---|
| `missing_debug_implementations` | 274 | 4 | Derive `Debug`; by hand for a type with a handle or a secret |
| `elided_lifetimes_in_paths` | 72 | 10 | `Foo<'_>` |
| `missing_copy_implementations` | 59 | 1 | Derive `Copy` on small types |
| `redundant_imports` | 45 | 53 | The 45 are `pg-model`'s, in its `specta` build only; the build without it is `no_std` and needs them |
| `variant_size_differences` | 10 | 0 | Box the large variant, or split the enum |
| `clippy::multiple_crate_versions` | 6 | 0 | Two versions of `syn`, `thiserror`, `weezl`, `windows-link`, `windows-sys`: one, or a reason for both |
| `let_underscore_drop` | 3 | 5 | Name the value and drop it |
| `naive_bytecount` | 1 | 0 | `memchr` if the crate has it, else an `expect` |
| `unused_crate_dependencies` | 0 | 0 | Cargo has it under its own name (`cargo::unused_dependencies`), on by default |
| `dead_code_pub_in_binary` | 0 | 843 | Reports public items that a library's own tests don't use. No program has a site |

Eight names were not known to the compiler and are checked again before use: `deprecated_llvm_intrinsic`, `implicit_provenance_casts`, `multiple_supertrait_upcastable`, `must_not_suspend`, `non_exhaustive_omitted_patterns`,
`resolving_to_items_shadowing_supertrait_items`, `shadowing_supertrait_items`, `unqualified_local_imports`. The same holds for clippy's `string_to_string` and `large_stack_frames`.

## Phase 13: calls that only some modules may make

- `disallowed_types` at `deny` for `std::process::Command`: 8 sites in code and 23 in tests, each with an `expect`. A crate with a `clippy.toml` of its own repeats the ban.
- Stage 1 of the roadmap adds the calls that write, delete, open a catalog or use the network to `disallowed-methods` (RM40, the few doors). The two are one change.
- `disallowed_macros` is not used: `print_stdout` and `print_stderr` deny the same.

## Not used, by decision

| Lints | Why |
|---|---|
| `exhaustive_structs`, `exhaustive_enums` | The crates have no users outside, and `#[non_exhaustive]` forces the `_` arms that phase 11 removes |
| `redundant_pub_crate`, `pub_with_shorthand`, `field_scoped_visibility_modifiers` | Against `unreachable_pub`, which is on: `pub(crate)` is the wanted form |
| `pub_use` | Exporting again is how a crate shows its surface |
| `little_endian_bytes`, `big_endian_bytes` | They flag the explicit form that is wanted |
| `shadow_reuse`, `shadow_unrelated`, `multiple_inherent_impl`, `question_mark_used`, `implicit_return`, `single_call_fn`, `min_ident_chars`, `many_single_char_names`, `similar_names`, `option_if_let_else`, `single_match_else`, `pattern_type_mismatch`, `rest_pattern_accessible_field`, `impl_trait_in_params`, `inline_trait_bounds`, `single_char_lifetime_names`, `missing_trait_methods` | They flag how this code is meant to be written |
| `float_arithmetic`, `non_ascii_literal`, `tests_outside_test_module` | The app works with floats, its texts are not ASCII, and its integration tests stand apart |
| `use_self`, `missing_const_for_fn`, `must_use_candidate`, `missing_inline_in_public_items`, `std_instead_of_core`, `std_instead_of_alloc`, `absolute_paths`, `arbitrary_source_item_ordering`, `default_numeric_fallback`, `unseparated_literal_suffix`, `unused_trait_names`, `let_underscore_untyped`, `missing_assert_message` | Changes without a gain in correctness |
| `missing_errors_doc`, `missing_panics_doc`, `doc_markdown`, `too_long_first_doc_paragraph`, `missing_docs_in_private_items` | Form of comments only |

Whole groups (`pedantic`, `nursery`, `restriction`) are not turned on. Each lint is chosen by itself.
