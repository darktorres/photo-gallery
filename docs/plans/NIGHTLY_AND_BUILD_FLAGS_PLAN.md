# Build flags, checks and the nightly compiler

> Record: content as of commit `26a39a84`, 2026-12-25.

Which compiler settings make the app faster, which tools of the nightly compiler find faults, what makes builds shorter, and whether the nightly compiler stays. The phase numbers are cited from the [roadmap](../ROADMAP.md).

## Status

| Phase | What | When | State |
|---|---|---|---|
| 1 | A baseline on today's code | After stage 6 | Not begun |
| 2 | Settings that a stable compiler has too | After stage 6 | Not begun |
| 3 | Measurements that need the nightly compiler | After stage 6 | Not begun |
| 4 | Fuzzing and address checks | From stage 1 on | Fuzzing runs with 8 targets (`fuzz/`). The rest isn't begun |
| 5 | Time and room that a build takes | After stage 6 | Not begun |
| 6 | Whether the nightly compiler stays | Before a first release at the latest | It is pinned (`rust-toolchain.toml`) |

**Decided:**

- The nightly compiler may be used for the product. What it costs: its date is raised by hand, a feature can break or change its name then, and crates that use one no longer build on the stable compiler.
- `x86-64-v3` may be used while the app runs on this kind of computer only. It is chosen again with the oldest processor supported, before a release (RM41).

## How it is measured

- In the container, by instruction counts (`just perf`, `just linux-bench`), so one run for each variant is enough. The baseline is made anew first ([OPEN_ITEMS](OPEN_ITEMS.md)).
- Settings are tried through the environment (`RUSTFLAGS`, `CARGO_PROFILE_BENCH_LTO`, `CARGO_PROFILE_BENCH_CODEGEN_UNITS`). `tools/linux.py` has to pass them on, which it doesn't yet. Each trial has a target folder of its own, outside the repository.
- **A change is taken** if the estimated cycles of a bench it touches fall by at least 3%, the tests pass, and hashes and thumbnails are the same byte for byte. Else it is closed with its numbers. A fault that is found is fixed whatever it costs.
- Numbers go to [PROFILING](../reference/PROFILING.md).

## Phase 1. The baseline

Two benches are missing: a PNG through `analyze`, and the search for similar image hashes. With the profile it is looked up what leads now; the older leads (`box_1d`) are out of date.

## Phase 2. Settings for speed

| ID | What | What is known |
|---|---|---|
| E1 | `-C target-cpu=x86-64-v3` | `Hash::distance` counts bits, and the basic instruction set has no instruction for it. First the assembler text with and without. JPEG, PNG and resizing choose their instructions while running |
| E5 | `lto` as `fat` or `thin`, with `codegen-units = 1` | Nothing is inlined between the crates today. Fat LTO of the Rust side alone gave 0.7% on the scan |
| E6 | Optimising by a recorded run (PGO) | After E5. Needs a way to renew the record |
| E9 | LTO across Rust and SQLite | Below. After E5 |
| E8 | The loops of `dct_64_to_16` in another order | In the code already, with the same bits. Only its gain isn't measured |
| E3 | Keeping the weights of a resize | They were 6% of a thumbnail. First it is counted how often the same pair of sizes comes up |
| E4 | `DECODE_MARGIN = 4` for thumbnails | A question of quality, not of speed: 28.5 against 21.2 million instructions for pictures just below the limit |

**E9. LTO across Rust and SQLite.** SQLite is built by Microsoft's compiler, or gcc in the container, and is outside Rust's LTO. What it can gain is the border between the two, called for each row: a few percent at most.

- Rust is built with `-Clinker-plugin-lto`, SQLite by clang with `-flto=thin`, and `lld-link` joins them. Clang's version must fit rustc's LLVM.
- The compiler is chosen for SQLite alone, in the build script of the SQLite fork. The usual variables would change every C part of the app.
- First to check: whether a static library was built with `/GL`, which `lld-link` can't read, and a clang of the right version in the container.
- Four builds are compared: as today; clang without LTO, which shows what the change of compiler alone does; thin; fat. The winner beats today's in instructions and in time on Windows. Fat is taken only if it also beats thin in both.

## Phase 3. Measurements with the nightly compiler

| ID | What | Why |
|---|---|---|
| N10 | `-Zannotate-moves` | Shows which of the app's own types are copied in memory; `memcpy`, `memset` and `malloc` were about 3% |
| N17 | `-Zremark-dir` | Whether the loops of the image hash and the resize use vector instructions |
| N12, N15 | `-Zprint-type-sizes`, `-Zmove-size-limit` | Types with wasted room, and large results given by value |
| N14 | `portable_simd` in the PNG fork (`png/unstable`) | 10 to 23% on other processors, by its authors. The only item here that could make the app faster |
| N16 | `-Zrandomize-layout` with several seeds | Code that relies on the order of fields |
| N19 | Two lints about pointers and new cases of foreign enums | No place found by search |
| N1 | `-Zub-checks=yes` on a release build of the tests | Tests check this in debug builds already |

## Phase 4. Fuzzing and address checks

- **N5. Fuzzing** goes by RM40. The targets that are missing are in [VALUE_PROVENANCE_PLAN](VALUE_PROVENANCE_PLAN.md), phase 0.
- **N6. Address checks** (`-Zsanitizer=address`) on the tests of `pg-codec`, `pg-video`, `pg-platform` and `pg-library` on Windows, where Rust and C meet. C libraries stay unchecked inside. First a small program shows that it links and runs.
- **N13. Coverage by branches,** from the tests and the fuzzer's inputs: which branches of the readers nothing reaches.

## Phase 5. Builds

First it is timed (T1, `cargo build --timings`): a full build, and one after a change of one line in `pg-model`. What takes the time decides which of these is tried.

| ID | What |
|---|---|
| E7 | Less debug information for foreign crates. The target folder had 48 GB once |
| N3 | `--jobs-frontend`, `-Zshare-generics` |
| N11 | Cargo's own options against needless rebuilds. CI already compares contents in place of times |
| N8 | Which crate and which step takes long |
| N2 | The Cranelift compiler for the app's own crates in debug builds, if generating code is a large share |
| N9 | Building the standard library too, only if E1 pays |

## Phase 6. The nightly compiler

It stays only if what it gives is worth moving the whole build. Candidates are N14, a setting of phase 3 or 5 that measured well, and section 5 as a group. Else the build goes back to the stable compiler, and the nightly one is used for the tools.

## 5. Unstable features with a use in the code

| Feature | Use | Without it |
|---|---|---|
| `windows_process_extensions_raw_attribute` | A helper process starts inside the job that ends it with its parent, as RM26 asks | The same by calling Windows directly |
| `nonpoison_mutex` and its kin | Locks without the question what a panic left behind | `unwrap_or_else(PoisonError::into_inner)`, which is the rule today |
| `mpmc_channel`, `oneshot_channel` | One dependency less; small savings | crossbeam |
| `iter_array_chunks` | Removes a small unsafe helper in the fork of the resize library | The helper |
| `windows_by_handle` | One unsafe call less | The call |

`float_mul_add_relaxed` and the like can't be used, since the image hash must have the same bits as its model.

The rest of the unstable features of the language, the library and the compiler were gone through in November 2026 (the books of 2026-09-22 and 2026-11-06), and none has a use here. The list with the reasons is in `26a39a84:docs/plans/NIGHTLY_AND_BUILD_FLAGS_PLAN.md`.
