"""Resumable results: JSON Lines with a torn-line rule, and a run-identity header for the resumable runs.

A results file holds one JSON object per line. A line is complete only when it ends in a newline and parses as a JSON
object. A line that does not is torn, left by an interrupted append: readers skip it, and the next append cuts the torn
tail off first, so the new rows start on their own line and the torn row is run again.

A checkpoint (Checkpoint) is such a file whose first line is the run's identity: a digest of the ordered inputs and of
every option that changes a result (run_identity). Resuming a file made under another identity stops with a message that
names the file to delete. Standard library only.
"""

import hashlib
import json
import os
import sys
from collections.abc import Iterable
from pathlib import Path

IDENTITY_KEY = "identity"
_CHUNK = 64 * 1024


def run_identity(items: Iterable[object], **options: object) -> str:
    """A digest of the ordered items (anything JSON-able, e.g. (path, label) pairs) and the options. Two runs resume each
    other only when the digests match. Items are hashed as they come, so a long list is not held in memory."""
    digest = hashlib.sha256(json.dumps(options, sort_keys=True).encode("utf-8"))
    for item in items:
        digest.update(b"\n" + json.dumps(item, sort_keys=True).encode("utf-8"))
    return digest.hexdigest()


def read_jsonl(path: Path) -> list[dict]:
    """The complete rows of `path`, in order. A torn line is skipped and counted in a message; a missing file has no rows."""
    if not path.exists():
        return []
    data = path.read_bytes()
    end = data.rfind(b"\n") + 1  # bytes through the last newline; the tail after it is torn when non-empty
    rows: list[dict] = []
    torn = 1 if end < len(data) else 0
    for line in data[:end].split(b"\n")[:-1]:
        try:
            row = json.loads(line)
        except ValueError:  # JSONDecodeError and UnicodeDecodeError
            torn += 1
            continue
        if isinstance(row, dict):
            rows.append(row)
        else:
            torn += 1
    if torn:
        print(f"{path.name}: skipping {torn} torn line(s), left by an interrupted append", flush=True)
    return rows


def _complete_end(f, size: int) -> int:
    """The byte offset just past the last newline of an open file of `size` bytes (0 when there is none), found by
    reading backward in chunks."""
    pos = size
    while pos > 0:
        start = max(0, pos - _CHUNK)
        f.seek(start)
        i = f.read(pos - start).rfind(b"\n")
        if i >= 0:
            return start + i + 1
        pos = start
    return 0


def append_jsonl(path: Path, rows: Iterable[dict]) -> None:
    """Appends one line per row. A torn tail left by an interrupted append is cut off first (and reported), so the new
    rows start on a line of their own."""
    lines = b"".join(json.dumps(row).encode("utf-8") + b"\n" for row in rows)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a+b") as f:
        size = f.seek(0, os.SEEK_END)
        if size:
            f.seek(size - 1)
            if f.read(1) != b"\n":
                end = _complete_end(f, size)
                print(f"{path.name}: cut {size - end} torn byte(s) left by an interrupted append", flush=True)
                f.truncate(end)
        f.write(lines)
        f.flush()


class Checkpoint:
    """The finished rows of one run, resumable. `key` names the field that identifies a row (default "id").

    A new file is started with its identity line. An existing file must carry the same identity, else SystemExit names the
    file to delete; its complete rows are then loaded, and a torn tail is skipped. finish() removes the file once the run's
    results are written elsewhere."""

    def __init__(self, path: Path, identity: str, key: str = "id") -> None:
        self.path = path
        self.key = key
        self.rows: dict[str, dict] = {}
        found = read_jsonl(path) if path.exists() else []
        if found and found[0] == {IDENTITY_KEY: identity}:
            for row in found[1:]:
                self.rows[str(row[key])] = row
            print(f"resuming: {len(self.rows)} rows already done ({path.name})", flush=True)
        elif found:
            sys.exit(
                f"{path} was made by a run with other inputs or options (or it is not a checkpoint): delete it to start over"
            )
        else:
            append_jsonl(path, [{IDENTITY_KEY: identity}])

    def done(self, row_id: object) -> dict | None:
        return self.rows.get(str(row_id))

    def add(self, row: dict) -> None:
        append_jsonl(self.path, [row])
        self.rows[str(row[self.key])] = row

    def finish(self) -> None:
        self.path.unlink(missing_ok=True)
