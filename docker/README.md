# The Linux environment in a container

The container is CI's Linux environment (`.github/workflows/ci.yml`): Ubuntu 26.04, the toolchain from
`rust-toolchain.toml`, Qt (the Justfile's `qt_version`), FFmpeg, ExifTool, and the pinned `just`, `cargo-deny`, `cargo-machete`,
`cargo-modules` (the module-graph check), ruff and markdownlint. It is a developer's Linux environment: the checks, the callgrind
benches, the fuzzer and the eval's Linux parts run in it. CI's Linux job runs the same steps natively on its runner, not in
this container (`docker/check.py` is the list). Docker Desktop must be running.

From the repository root, through the Justfile:

| Command                       | What it does                                                                                                                                                                            |
|-------------------------------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `just linux-build`            | builds the images: `pg-dev` (the checks), `pg-tools` (the benches and the fuzzer) and `pg-eval` (the eval's Linux parts)                                                                |
| `just check-linux`            | the Linux job of CI, step by step (`docker/check.py`), on the working tree                                                                                                              |
| `just check-linux-head`       | the same, on the committed HEAD (a shallow clone of it), uncommitted changes left out                                                                                                   |
| `just perf`                   | the callgrind benches of HEAD, gated against `docs/perf/baseline.json` (±1%); `just perf --update` after a change that should move the counts                                           |
| `just fuzz-smoke 60`          | each fuzz target for 60 seconds (`fuzz/`); a crash leaves its input in `fuzz/artifacts/`                                                                                                |
| `just linux-eval SCRIPT ARGS` | an eval script under `eval/` in `pg-eval`, on the working tree: the JPEG comparisons (`eval/jpeg-decoders/linux_build.py`, `linux.py`, `harness_linux.py`, `restart.py`, `encoders.py`) |
| `just linux-driver OUT`       | a headless Linux `pg-driver` (release, no Qt) of the working tree, copied into the host folder `OUT`: a Linux binary to run on any Linux host                                |
| `just linux-shell`            | a shell in `pg-dev`, on the working tree                                                                                                                                                |

`tools/linux.py` is what those recipes run. It builds the image on every call (Docker's layer cache makes an up-to-date build a quick no-op), passes the versions in, and mounts
the repository. The images are built with the versions the Justfile pins (`just_version`,
`cargo_deny_version`, `cargo_machete_version`, `cargo_modules_version`, `cargo_fuzz_version`, `kache_rev`,
`qt_version`, `aqtinstall_commit`, `exiftool_version`, `exiftool_source_url`, `exiftool_source_sha256`, `uv_version`, `node_version`, `node_linux_x64_sha256`) and the
gungraun version in `Cargo.lock`. The Dockerfile repeats two of them as defaults (`UV_VERSION`, `RUSTUP_INIT_SHA256`), and `tools/test_ci_files.py` fails when a copy differs from the Justfile. (ruff is pinned in the `lint` group of `pyproject.toml`.) Build the image by hand
only through `linux-build`: without the build arguments the build fails at the first step that uses an empty value, since nothing checks them up front.

Each command runs in a new container, removed when the command ends, so its output is in that run's logs. The compiled
state is in Docker's named volumes, which outlive the containers, so a run reuses the last run's build.

`docker/check.py` runs the steps of CI's Linux job in CI's order and stops at the first failure. The cargo-deny step is
retried up to three times, 30 s apart, as CI does. It also fails when a test prints `skipped:` or a line ending in
`: skipped` (the test checked nothing).

The bench runs (`just perf`, `just linux-bench`, and `just linux-eval`, whose JPEG comparison runs callgrind) start their containers with `--security-opt seccomp=unconfined`. Gungraun
runs valgrind under `setarch -R` (ASLR off, as the baseline was measured), and Docker's default seccomp profile refuses
the personality call that needs. The checks also run unconfined, because the mount-watch test creates a user namespace, which the default profile refuses for a non-root user. The fuzzer keeps the default profile.

## What the container runs as

The checks run as the user `pg` (UID 1001, the GitHub runner's user), not root. Root ignores file permissions, so the
tests that need a file the process can't read or write skip as root and pass without checking anything. `pg` is what
makes them check.

The `/proc` device test (`crates/platform/src/dir.rs`) needs no Docker flag: it compares each entry with its own
device, so masked paths under `/proc` are correct, not a failure.

## Volumes and caches

- Build output (`/cargo-target`), the registry (`/home/pg/.cargo/registry`) and the git checkouts (`/home/pg/.cargo/git`)
  are Docker named volumes: `pg-cargo-target`, `pg-cargo-registry` and `pg-cargo-git`. The repository's own `target`
  folder is not touched, except `target/linux-head`: the launcher creates it on every command and refills it with a clone of HEAD. The first run compiles everything; later runs reuse it. To start from nothing:
  `docker volume rm pg-cargo-target`.
- kache's store is the `pg-kache` volume at `/kache`. Every rustc in the container goes through it (`RUSTC_WRAPPER`),
  so a run after `docker volume rm pg-cargo-target` gets the compiled crates back from it. `KACHE_MAX_SIZE` caps it at 30 GiB.
  kache is built from our fork (darktorres/kache) at the commit `kache_rev` pins in the Justfile.
- The checks' test volumes: `pg-test-volume` at `/test-volume` (`PG_TEST_DIR`), and `pg-ram-volume`, an ext4 file system on the Docker VM's RAM disk (`/dev/ram0`) at `/other-volume` (`PG_TEST_OTHER_VOLUME`, for the park test). A restart of the Docker VM empties `pg-ram-volume`.
- With `PG_LINUX_CACHE=<folder>` set, the cargo, bench and kache volumes above are folders under that folder instead, and so is the eval's `pg-eval` volume. The "compiled state is in Docker's named volumes" statement above is the default only.
- The benches keep their target and their data in `pg-bench`. `just perf` reads the bench data from the folder
  `PG_BENCH_DATA_SOURCE` names in `.env`, mounted read-only (`docs/reference/PROFILING.md`).
- A volume made by another user cannot be written by `pg`. The fix is to hand it to `pg` once:
  `docker run --rm --user root --entrypoint chown -v pg-cargo-target:/cargo-target -v pg-cargo-registry:/home/pg/.cargo/registry -v pg-cargo-git:/home/pg/.cargo/git pg-dev -R pg:pg /cargo-target /home/pg/.cargo/registry /home/pg/.cargo/git`
  `tools/linux.py` hands its test volumes (`pg-test-volume`, `pg-ram-volume`) to `pg` itself on creation. `pg-bench`, `pg-kache` and `pg-eval` are created owned by `pg` in the image, so a new volume of each needs no step.
- The eval's sources, builds, inputs and clone are in `pg-eval`, mounted at `/eval`. Two folders from `.env` are mounted
  when set: `PG_JPEG_SRC_DIR` (the JPEG comparison's photos, read-only) and `PG_JPEG_ENC_DIR` (the encoder comparison's work
  folder, which Windows' `gpu_encoders.py` writes into too).
- The ANN bake-off's CPU worker (`eval/ann/cpu_worker.py`) runs in `pg-eval` through `tools/linux.py ann-worker`, which
  `eval/ann/methods.py` calls with a job file: the folders the job names are mounted (its output folder read-write, its
  inputs read-only), and the worker reads a copy of the job with the container's paths.
- Every host folder mounted must be one Docker Desktop shares (Settings > Resources > File sharing, its
  `FilesharingDirectories`). For any other folder, `docker run` waits, printing nothing, until the "share this
  folder?" prompt in Docker Desktop's window is answered. `tools/linux.py` checks each host folder against that list
  before it starts a container, and fails at once on one that isn't shared. The folders the recipes mount: the checkout,
  `PG_BENCH_DATA_SOURCE`, `PG_JPEG_SRC_DIR`, `PG_JPEG_ENC_DIR`, the OUT folder of `just linux-driver`, the folders under `PG_LINUX_CACHE` when it is set, and the folders of an ANN job (by default under
  `PG_CACHE_DIR`'s `ann`).

## Scope

The container runs the Linux checks, benches, fuzzer and the eval's Linux parts. The Windows job (`just lint`, `just test`, the Qt desktop app,
`just shots`) still runs on Windows. The container does not reproduce a Windows drive or a WSL drvfs mount; the one
check that needs one (S-17.7's renumbering, the S-17.7 plan (removed in edb432f3 on 2026-11-14; `git show 7086cc5:docs/temp/S17_7_PLAN.md` still has it)) needed WSL only to run binaries, and WSL is retired (`docs/reference/REFACTOR_DESIGN.md`), so no check needs it now.
