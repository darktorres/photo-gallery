#!/usr/bin/env python3
"""CI's Linux job (.github/workflows/ci.yml, the `linux` job) in the container's /work (the repository), step by step, in CI's
order: the same commands the Justfile's recipes run (`just lint`, `just deny`, `just modgraph`, `just test`, `just qmltest`,
`just test-tools`, `just test-eval`). The steps that prepare the runner (the pins, the apt packages, ExifTool, the Qt kit,
the caches) are the image's (docker/Dockerfile). The recipes themselves are not run: `just` would load the repository's
`.env`, which describes the Windows machine (dotenv-load), so each command is run here with the environment the pins step
sets (PG_QT_DIR, from the image's QMAKE). Each step stops the run on failure, as in CI.

Run it through the launcher, from the repository root: `just check-linux` (tools/linux.py check), which builds the image
and mounts the working tree here. A step that CI retries (the dependency check, which fetches the advisory database) is
retried here the same way.

A test that can't check what it is for returns early and passes, after it prints `skipped: <reason>`
(`pg_platform::testing::skip`) or `<tool> not found: skipped` (missing_tool). The container runs as `pg`, so none of the
permission-based tests should skip: any skip fails this step, since such a test checked nothing.
"""

import os
import re
import subprocess
import sys
import time
from pathlib import Path

# tools/, for pgtools: the Justfile's pins are read from its text (pgtools.just_value), as the recipes that take them pass them.
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))

from pgtools import just_value

REPO = Path(__file__).resolve().parent.parent
SKIPPED = re.compile(r"skipped: |: skipped$")

# Skips this container cannot avoid, each with its reason. A skip is exempt only when its line matches one of these exactly,
# so any other skip still fails the run.
EXEMPT_SKIPS = {
    "skipped: PG_TEST_OTHER_VOLUME names no directory on a second real volume (its drive is not a real disk)": (
        "the park test's cross-volume case needs a second real disk; the container's second volume is a RAM disk, which the "
        "drive policy refuses by design (tools/linux.py other_volume). The case is not run in this container."
    ),
}


def lint_tool_pins() -> list[str]:
    """The arguments of `just _lint-tools`: each pinned tool's version, as tools/check_lint_tools.py checks it."""
    return [
        "--cargo-deny", just_value("cargo_deny_version"),
        "--cargo-machete", just_value("cargo_machete_version"),
        "--just", just_value("just_version"),
        "--cargo-modules", just_value("cargo_modules_version"),
        "--uv", just_value("uv_version"),
    ]  # fmt: skip


def run(title: str, command: list[str]) -> list[str]:
    """Runs one step with its output printed, and returns its lines. A failure stops the run with its exit status."""
    print(f"\n== {title}", flush=True)
    print("+ " + " ".join(command), flush=True)
    process = subprocess.Popen(
        command, cwd=REPO, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace"
    )
    lines = []
    assert process.stdout is not None  # the pipe is set above
    for line in process.stdout:
        print(line, end="", flush=True)
        lines.append(line)
    code = process.wait()
    if code != 0:
        sys.exit(code)
    return lines


def python(script: str, *args: str) -> list[str]:
    return [sys.executable, str(REPO / script), *args]


# What `just deny` checks: advisories, banned crates and sources. Licences are not checked (the Justfile's `deny` recipe
# says why).
DENY_CHECKS = ["advisories", "bans", "sources"]


def deny_check(config: str, manifest: str) -> list[str]:
    """`cargo deny` of one of the repository's workspaces, with its own policy file (the Justfile's `deny` recipe)."""
    return ["cargo", "deny", "--config", config, "--manifest-path", manifest, "check", *DENY_CHECKS]


def retried(title: str, commands: list[list[str]], attempts: int = 3) -> None:
    """A step that CI runs under a retry loop (`just deny`, three tries with a pause): every command in it, in order."""
    for attempt in range(1, attempts + 1):
        try:
            for command in commands:
                run(title, command)
        except SystemExit as failed:
            if attempt == attempts:
                raise
            print(f"{title} failed (attempt {attempt} of {attempts}, exit {failed.code}): retrying", flush=True)
            time.sleep(30)
        else:
            return


def main() -> None:
    # The QML tools and the build read Qt from PG_QT_DIR (the kit's folder, the parent of the image's qmake's bin).
    os.environ.setdefault("PG_QT_DIR", str(Path(os.environ["QMAKE"]).parent.parent))

    # `just lint`: the Justfile's `_qt` and `_lint-tools` checks, then tools/lint.py, then the QML lint (`lint-qml`).
    run("Qt kit (tools/check_qt.py)", python("tools/check_qt.py"))
    run("Lint tools at their pins (tools/check_lint_tools.py)", python("tools/check_lint_tools.py", *lint_tool_pins()))
    run("Lint (tools/lint.py: formatting, clippy, docs, lockfiles, crate boundaries, Python, Markdown)", python("tools/lint.py"))
    run("QML lint (tools/lint_qml.py)", python("tools/lint_qml.py"))

    # `just deny`: CI's own step, retried.
    deny = [
        ["cargo", "deny", "check", *DENY_CHECKS],
        deny_check("fuzz/deny.toml", "fuzz/Cargo.toml"),
        deny_check("eval/jpeg-decoders/deny.toml", "eval/jpeg-decoders/Cargo.toml"),
        deny_check("eval/png-decoders/deny.toml", "eval/png-decoders/Cargo.toml"),
    ]
    retried("Dependencies (cargo-deny: advisories, bans, sources)", deny)

    # `just modgraph`, on the Linux target: the Unix-only modules (pg-platform's cfg(unix) halves) are in this graph only.
    run("Module cycles (the text scan)", python("tools/modgraph/module_graph.py"))
    run("Module cycles (the compiler's module graph, on the Linux target)", python("tools/modgraph/compiler_graph.py"))

    # `just test --no-fail-fast`. --show-output keeps the printed lines of passing tests too (libtest captures them
    # otherwise), so the skip lines reach the check below.
    lines = run(
        "Tests (the whole workspace)",
        ["cargo", "test", "--workspace", "--locked", "--features", "pg-driver/fault", "--no-fail-fast", "--", "--show-output"],
    )
    skipped = [line.rstrip() for line in lines if SKIPPED.search(line)]
    for line in skipped:
        if line in EXEMPT_SKIPS:
            print(f"\nNOTE: exempt skip: {line}\n  reason: {EXEMPT_SKIPS[line]}", flush=True)
    skips = [line for line in skipped if line not in EXEMPT_SKIPS]
    if skips:
        print("\nFAILED: tests skipped, so they passed without checking anything:", file=sys.stderr)
        print("\n".join(skips), file=sys.stderr)
        sys.exit(1)

    # The eval decoders are a separate workspace (eval/jpeg-decoders, its own Cargo.lock): no step above builds it.
    run("Eval decoders (their own workspace)", ["cargo", "check", "--manifest-path", "eval/jpeg-decoders/Cargo.toml", "--locked"])

    # `just qmltest`.
    run("QML tests (tools/qmltest.py)", python("tools/qmltest.py"))

    # `just test-tools` and `just test-eval`.
    run("Python tools tests", [sys.executable, "-m", "unittest", "discover", "-s", "tools", "-p", "test_*.py"])
    # The project's environment (`uv run`, as `just test-eval` runs them): its default groups hold numpy and Pillow, which
    # the bench and viewer tests import. The lint environment this script runs in has neither.
    run("Eval tools tests", ["uv", "run", "python", "-m", "unittest", "discover", "-s", "eval", "-p", "test_*.py"])

    print("\nAll Linux checks passed.")


if __name__ == "__main__":
    main()
