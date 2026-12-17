#!/usr/bin/env python3
"""The lint steps, the same on every OS: `just lint`. The clippy and docs steps cover the whole workspace, so on Windows
they also check the code that compiles only there (cfg(windows)). The QML lint is its own recipe (`just lint-qml`,
tools/lint_qml.py), since it reads the build's output. Stops at the first step that fails.

The lint tools (ruff and markdownlint) come from the repository or PATH (tools/pgtools.py); `just lint` checks their
versions first (tools/check_lint_tools.py).
"""

import argparse
import os
import shutil
import sys
from pathlib import Path

from pgtools import fail, lint_tool, load_env_file, run

# Each step is a command; `ruff` and `markdownlint` are resolved to the tool they name (see `resolved`).
STEPS = [
    ["cargo", "fmt", "--all", "--check"],
    ["cargo", "clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"],
    # The features the workspace step does not turn on (tools/check_feature_coverage.py checks that every feature has one).
    ["cargo", "clippy", "-p", "pg-gallery", "--features", "dhat-heap", "--all-targets", "--locked", "--", "-D", "warnings"],
    ["cargo", "clippy", "-p", "pg-model", "--features", "specta", "--all-targets", "--locked", "--", "-D", "warnings"],
    ["cargo", "clippy", "-p", "pg-app", "--features", "fault", "--all-targets", "--locked", "--", "-D", "warnings"],
    ["cargo", "clippy", "-p", "pg-driver", "--features", "fault", "--all-targets", "--locked", "--", "-D", "warnings"],
    # The verification build's instruments: pg-dbfile's step counter, which pg-catalog's feature also turns on.
    [
        "cargo",
        "clippy",
        "-p",
        "pg-dbfile",
        "-p",
        "pg-catalog",
        "--features",
        "instrumented",
        "--all-targets",
        "--locked",
        "--",
        "-D",
        "warnings",
    ],
    # The Qt-thread test's seam (`just test-qt` runs it): compiled only with this feature.
    ["cargo", "clippy", "-p", "pg-desktop", "--features", "qt-thread-test", "--all-targets", "--locked", "--", "-D", "warnings"],
    ["cargo", "check", "-p", "pg-model", "-p", "pg-client", "--locked", "--target", "wasm32-unknown-unknown"],
    # The workspaces outside the root (fuzz and eval/*-decoders have their own lockfiles): their lock must not be stale.
    ["cargo", "metadata", "--locked", "--manifest-path", "fuzz/Cargo.toml", "--format-version", "1"],
    # The fuzz targets ship as test code (`just fuzz-smoke` runs them in the container): the root's format and lint gates.
    ["cargo", "fmt", "--manifest-path", "fuzz/Cargo.toml", "--check"],
    ["cargo", "clippy", "--manifest-path", "fuzz/Cargo.toml", "--all-targets", "--locked", "--", "-D", "warnings"],
    ["cargo", "metadata", "--locked", "--manifest-path", "eval/jpeg-decoders/Cargo.toml", "--format-version", "1"],
    ["cargo", "metadata", "--locked", "--manifest-path", "eval/png-decoders/Cargo.toml", "--format-version", "1"],
    # The non-Rust lockfiles: uv.lock (the Python environments) and tools/lint's package-lock.json (markdownlint). A stale one
    # fails here, not at the next install.
    ["uv", "lock", "--check"],
    ["npm", "ci", "--dry-run", "--prefix", "tools/lint", "--no-audit", "--no-fund"],
    ["cargo", "doc", "--workspace", "--no-deps", "--document-private-items", "--locked"],
    ["cargo", "machete", "crates"],
    ["ruff", "format", "--check", "."],
    ["ruff", "check", "."],
    ["markdownlint", "**/*.md"],
]
# The docs step's warnings are errors.
DOC_FLAGS = {"RUSTDOCFLAGS": "-D warnings"}


def resolved(cmd: list[str]) -> list[str]:
    """`cmd` with its program's path in place of the name, which must be found (npm is npm.cmd on Windows)."""
    if cmd[0] in ("npm", "uv"):
        exe = shutil.which(cmd[0])
        if exe is None:
            fail(f"{cmd[0]} is not on PATH: it is needed to check its lockfile")
        return [exe, *cmd[1:]]
    if cmd[0] not in ("ruff", "markdownlint"):
        return cmd
    exe = lint_tool(cmd[0])
    if exe is None:
        fail(f"{cmd[0]} is not installed: run `just lint-tools-setup`")
    return [exe, *cmd[1:]]


def main() -> None:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    parser.parse_args()
    load_env_file()
    for step in STEPS:
        env = {**os.environ, **DOC_FLAGS} if step[:2] == ["cargo", "doc"] else None
        # `cargo metadata` prints the whole graph; the check is only that it resolves.
        run(resolved(step), env, quiet=step[:2] == ["cargo", "metadata"])
    # The crate boundaries (tools/boundaries.py): the crate layers, acyclic dev edges, re-exports, and the platform rule
    # (the OS calls and branches are in pg-platform), and the units of sizes (no shift and no `* 1024`).
    run([sys.executable, str(Path(__file__).resolve().parent / "boundaries.py")])
    # Every feature of the workspace is compiled by a step above, by a dependency, or named as allowed
    # (check_feature_coverage.py).
    run([sys.executable, str(Path(__file__).resolve().parent / "check_feature_coverage.py")])
    # The FFmpeg pin: a month-end build BtbN has not dropped, at the commit the static build uses (tools/check_ffmpeg_pin.py).
    run([sys.executable, str(Path(__file__).resolve().parent / "check_ffmpeg_pin.py")])
    # The live docs cite no line numbers and name only paths that exist (tools/check_doc_refs.py).
    run([sys.executable, str(Path(__file__).resolve().parent / "check_doc_refs.py")])
    print("lint: every step passed")


if __name__ == "__main__":
    main()
