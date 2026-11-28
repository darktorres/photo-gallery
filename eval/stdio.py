"""UTF-8 console output for the eval scripts. Redirected on Windows, Python writes the console's code page (cp1252 here),
which cannot hold characters such as "≥" or some image paths; this sets the standard streams to UTF-8 instead."""

import sys


def use_utf8_output() -> None:
    """Sets stdout and stderr to UTF-8, with backslashreplace for any character a stream still cannot hold, so a print never
    stops a run. Call it first thing in each entry script (common.py does, for every script that imports it)."""
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="backslashreplace")
