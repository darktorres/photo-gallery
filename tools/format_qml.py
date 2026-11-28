#!/usr/bin/env python3
"""Formats the tracked QML files in place with the Qt kit's qmlformat (`just fmt`, every OS). The files are the repository's
own (git ls-files, vendor/ left out), so an untracked scratch file is not touched.

The kit is PG_QT_DIR (from the environment or .env), and qmlformat is read from its bin folder, never from PATH, as
tools/lint_qml.py reads its tools: another Qt on PATH cannot format against a different version.
"""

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


def main() -> int:
    load_env_file()
    tool = str(qt_kit().tool("qmlformat"))
    files = tracked_qml()
    if not files:
        print("format_qml: no tracked QML files")
        return 0
    # One qmlformat call per batch keeps the command line short; --inplace writes each file back.
    for start in range(0, len(files), 50):
        batch = files[start : start + 50]
        subprocess.run([tool, "--inplace", *batch], cwd=REPO, check=True)
    print(f"format_qml: {len(files)} QML files formatted")
    return 0


if __name__ == "__main__":
    sys.exit(main())
