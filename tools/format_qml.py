#!/usr/bin/env python3
"""Formats the tracked QML files in place with the Qt kit's qmlformat (`just fmt`, every OS). The files are the repository's
own (git ls-files, vendor/ left out), so an untracked scratch file is not touched.

`--check` changes nothing: it runs qmlformat to stdout for each file, lists the files whose text would change, and exits 1
if there are any (exit 0 when all are formatted). Any other argument is an error.

The kit is PG_QT_DIR (from the environment or .env), and qmlformat is read from its bin folder, never from PATH, as
tools/lint_qml.py reads its tools: another Qt on PATH cannot format against a different version.
"""

import argparse
import subprocess
import sys
from pathlib import Path

from pgtools import load_env_file, qt_kit

REPO = Path(__file__).resolve().parent.parent


def tracked_qml() -> list[str]:
    listed = subprocess.run(["git", "ls-files", "-z", "--", "*.qml"], cwd=REPO, capture_output=True, check=True).stdout.decode(
        "utf-8"
    )
    return [name for name in listed.split("\0") if name and not name.startswith("vendor/")]


def formatted_text(tool: str, name: str) -> bytes:
    """qmlformat's output for one file, on stdout; the file itself is not written. Its line ends are LF, as the
    --inplace output's are: on Windows, qmlformat's stdout has CRLF, which is not a formatting change."""
    result = subprocess.run([tool, str(REPO / name)], cwd=REPO, capture_output=True, check=True)
    return result.stdout.replace(b"\r\n", b"\n")


def unformatted(tool: str, files: list[str]) -> list[str]:
    """The files whose text qmlformat would change."""
    return [name for name in files if formatted_text(tool, name) != (REPO / name).read_bytes()]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Format the tracked QML files with qmlformat, or check that they are formatted.")
    parser.add_argument("--check", action="store_true", help="change nothing; list the unformatted files; exit 1 if any")
    args = parser.parse_args(argv)
    load_env_file()
    tool = str(qt_kit().tool("qmlformat"))
    files = tracked_qml()
    if not files:
        print("format_qml: no tracked QML files")
        return 0
    if args.check:
        changed = unformatted(tool, files)
        for name in changed:
            print(f"not formatted: {name}")
        if changed:
            print(f"format_qml --check: {len(changed)} of {len(files)} QML files are not formatted (`just fmt` formats them)")
            return 1
        print(f"format_qml --check: all {len(files)} QML files are formatted")
        return 0
    # One qmlformat call per batch keeps the command line short; --inplace writes each file back.
    for start in range(0, len(files), 50):
        batch = files[start : start + 50]
        subprocess.run([tool, "--inplace", *batch], cwd=REPO, check=True)
    print(f"format_qml: {len(files)} QML files formatted")
    return 0


if __name__ == "__main__":
    sys.exit(main())
