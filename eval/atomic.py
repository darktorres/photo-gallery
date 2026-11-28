"""Atomic writes for the eval's outputs. A later run reads these files, so a file must appear whole or not at all.

Each write goes to a unique temporary name beside the target, is flushed, and then replaces the target in one step. An
interrupted writer leaves only its temporary name, which nothing reads. A multi-file set writes its completion marker
(bench_ann's meta.json, plant's planted.json, ann's verify_meta.json) last, with these helpers, so a reader that finds the
marker finds the set complete. Standard library only.
"""

import os
import tempfile
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from pathlib import Path
from typing import BinaryIO


@contextmanager
def atomic_path(path: Path) -> Iterator[Path]:
    """Yields a unique temporary path in path's folder (the folder must exist). On a clean exit the temporary file replaces
    `path`; on an exception it is removed and the exception goes on. Write the temporary file to completion inside the
    block; the replace happens when the block ends."""
    fd, name = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.", suffix=".tmp")
    os.close(fd)
    tmp = Path(name)
    try:
        yield tmp
        tmp.replace(path)
    except BaseException:
        tmp.unlink(missing_ok=True)
        raise


def atomic_write(path: Path, save: Callable[[BinaryIO], object]) -> None:
    """Calls save(f) with a binary file open on a temporary name, then flushes it to disk and replaces `path`. Use it where
    the writer needs a file object (np.save on an open file does not add a .npy suffix; on a name it does)."""
    with atomic_path(path) as tmp, tmp.open("wb") as f:
        save(f)
        f.flush()
        os.fsync(f.fileno())


def atomic_bytes(path: Path, data: bytes) -> None:
    """Writes `data` to `path` atomically."""
    atomic_write(path, lambda f: f.write(data))


def atomic_text(path: Path, text: str, encoding: str = "utf-8") -> None:
    """Writes `text` to `path` atomically, encoded as `encoding`."""
    atomic_bytes(path, text.encode(encoding))
