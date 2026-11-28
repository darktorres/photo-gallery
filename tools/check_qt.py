#!/usr/bin/env python3
"""Fails with the fix when PG_QT_DIR (the environment, or `.env`) is not the Qt kit the Justfile pins (`qt_version`): the
folder with `bin/qmake`, of that version (the msvc2022_64 kit on Windows, gcc_64 on Linux). The Justfile's recipes that link
Qt depend on it.
"""

from pgtools import load_env_file, qt_kit


def main() -> None:
    load_env_file()
    qt_kit()  # ends the program with the one message when PG_QT_DIR is not the pinned kit (pgtools.qt_problem)


if __name__ == "__main__":
    main()
