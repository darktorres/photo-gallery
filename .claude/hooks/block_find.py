#!/usr/bin/env python3
"""PreToolUse hook for Bash: blocks a command that runs `find`.

`find` walks whatever folder it is given, and `find /` walks the whole disk. The Glob tool (file patterns) and the Grep tool
(content search) take a folder and are fast, so they replace it.

Only the program counts: `find` as a command word, at the start of a command, after a separator (`;` `&` `|` `(` `{` a
backtick, a newline or `$(`), or after a wrapper (`sudo`, `env`, `exec`, `nohup`, `time`, `xargs`, `then`, `do`, `else`, or
`NAME=value`). It may be path-qualified, with or without `.exe`, and any case. The word anywhere else is allowed: as an
argument, a flag, in quotes, or inside a name such as `findstr` or `findmnt`.

The hook reads the tool call as JSON on stdin; exit status 2 blocks the call and shows the message to the model. Input that
isn't a shell call with a command is allowed, so the tool reports the malformed call itself.
"""

import json
import re
import sys

COMMAND_WORD = re.compile(
    r"""
    (?:^|[;&|(){}`\n]|\$\()                                # the start of a command: the string's start, a separator, or $(
    \s*
    (?:(?:\w+=\S*|sudo|env|exec|nohup|time|xargs|then|do|else)\s+)*   # wrappers and NAME=value assignments
    (?:\S*[/\\])?                                          # a path to the program
    find(?:\.exe)?                                         # the program
    (?=\s|$)                                               # a word of its own: arguments follow, or nothing
    """,
    re.IGNORECASE | re.VERBOSE | re.MULTILINE,
)

MESSAGE = (
    "Blocked: do not run `find`. It walks whatever folder it is given, and `find /` walks the whole disk. Use the Glob tool "
    "(file patterns) or the Grep tool (content search) with a folder instead."
)


def main() -> None:
    try:
        payload = json.load(sys.stdin)
        command = payload["tool_input"]["command"]
    except (ValueError, KeyError, TypeError):
        return
    if not isinstance(command, str):
        return
    if COMMAND_WORD.search(command):
        print(MESSAGE, file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    main()
