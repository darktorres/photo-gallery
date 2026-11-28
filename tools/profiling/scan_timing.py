#!/usr/bin/env python3
"""Wall-clock timing of a library scan. One library, three timed scans, each into the catalog of its run:
  first      a fresh catalog, the library scanned from nothing;
  unchanged  the same library scanned again, nothing changed;
  renumbered every file renamed to another number in its own folder (its folder and content kept), then scanned again:
             each file is paired with its row, not made new (the S-17.7 plan that asked for it was removed 2026-11-14;
             the step stays here, last committed at 7086cc5).
Not gated: perf-compare.py reads callgrind outputs only. The numbers go into the profiling reference, with the commit, the binary,
the drive the library is on and whether the caches were dropped.

    python3 tools/profiling/scan_timing.py DEV LIBRARY WORK [--drop-caches]
      DEV             a built pg-driver binary (the developer's driver of the library job); time a release build. Each timed
                      run includes the driver's start and its quiet wait (a fraction of a second)
      LIBRARY         the library folder. If it does not exist, it is made with synthetic_library.py: 100 folders of 100
                      files, 10,000 in all (about 15 GB; not timed)
      WORK            a scratch folder: catalog/ is made fresh by every run, and each scan's output is kept beside it
      --drop-caches   drop the page cache before each timed scan (as root): a cold read of the library's metadata
The renumbering is what the scan pairs (the same folder, size, mtime and identity under a new name). The library is
renumbered in place, so a second run of this script on the same LIBRARY renumbers it back, and both timings stay valid.
"""

import os
import re
import subprocess
import sys
import time
from pathlib import Path

# tools/, for pgtools: Python puts only this script's own folder on the path.
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from pgtools import fail, remove_tree

REPO = Path(__file__).resolve().parent.parent.parent
PATTERN = re.compile(r"IMG_(\d{2})_(\d+)\.(\w+)$")


def usage() -> None:
    fail("usage: scan_timing.py GALLERY LIBRARY WORK [--drop-caches]")


def drop_caches() -> None:
    """Drops the page cache (root only): the flush, then the drop."""
    os.sync()
    try:
        Path("/proc/sys/vm/drop_caches").write_text("3", encoding="utf-8")
    except OSError as error:
        fail(f"dropping the caches needs root: {error}")


def timed(label: str, command: list[str], work: Path, drop: bool) -> None:
    """Runs a scan with its output in WORK/<label>.log, and prints its wall-clock seconds."""
    if drop:
        drop_caches()
    start = time.perf_counter()
    with (work / f"{label}.log").open("w", encoding="utf-8") as log:
        result = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, check=False)
    elapsed = time.perf_counter() - start
    if result.returncode != 0:
        fail(f"{label} failed, see {work / (label + '.log')}")
    print(f"{label:<11} {elapsed:9.3f} s")


def renumber(library: Path) -> int:
    """Moves each file's number to the other range (0..999 to 1000..1999 and back), in two phases through temporary names, so
    no rename lands on a name still in use. Every name is checked before the first rename: a temporary name already in use
    or a target taken by a file that is not moved stops the run with the library as it was. Returns the number of files
    moved."""
    moves: list[tuple[Path, Path, Path]] = []
    for folder in sorted(p for p in library.iterdir() if p.is_dir()):
        for index, name in enumerate(sorted(p.name for p in folder.iterdir())):
            match = PATTERN.match(name)
            if not match:
                continue
            number = int(match[2])
            new = number + 1000 if number < 1000 else number - 1000
            target = folder / f"IMG_{match[1]}_{new:03d}.{match[3]}"
            moves.append((folder / name, folder / f".renumber-{index}", target))
    sources = {source for source, _, _ in moves}
    for _, temporary, target in moves:
        if temporary.exists():
            fail(f"renumber: {temporary} is in use (a leftover of an earlier run?): nothing was renamed")
        if target.exists() and target not in sources:
            fail(f"renumber: {target} is in use: nothing was renamed")
    for source, temporary, _ in moves:
        source.rename(temporary)
    for _, temporary, target in moves:
        temporary.rename(target)
    return len(moves)


def main() -> None:
    args = sys.argv[1:]
    drop = "--drop-caches" in args
    args = [a for a in args if a != "--drop-caches"]
    if len(args) != 3:
        usage()
    dev, library, work = Path(args[0]), Path(args[1]), Path(args[2])
    if not os.access(dev, os.X_OK):
        fail(f"{dev} is not an executable")
    if not library.is_dir():
        maker = [sys.executable, str(REPO / "tools" / "profiling" / "synthetic_library.py"), str(library)]
        subprocess.run([*maker, "--folders", "100", "--per-folder", "100"], check=True)
    files = sum(1 for p in library.rglob("*") if p.is_file())
    print(f"library {library}: {files} files")
    if files == 0:
        fail(f"no files under {library}")

    work.mkdir(parents=True, exist_ok=True)
    catalog = work / "catalog"
    remove_tree(catalog)
    head = subprocess.run(["git", "-C", str(REPO), "rev-parse", "--short", "HEAD"], capture_output=True, text=True, check=False)
    if head.returncode == 0:
        status = subprocess.run(["git", "-C", str(REPO), "status", "--porcelain"], capture_output=True, text=True, check=False)
        changed = len(status.stdout.splitlines())
        print(f"pg-driver {dev}, built from the tree at {head.stdout.strip()} with {changed} changed paths")
    else:
        print(f"pg-driver {dev} (not a git checkout: the commit it was built from is for the caller to record)")
    print(f"caches: {'dropped before each scan' if drop else 'as they are'}")

    # The first run adds the library and scans it; the later ones rescan every folder in the catalog (`run` does that).
    scan = [str(dev), "run", "--home", str(work), "--passes", "scans"]
    timed("first", [*scan, "--add", str(library)], work, drop)
    timed("unchanged", scan, work, drop)
    # Every file's number moves to the other range. Not timed.
    print(f"renumbered {renumber(library)} files")
    timed("renumbered", scan, work, drop)
    print(f"logs: {work}/{{first,unchanged,renumbered}}.log")


if __name__ == "__main__":
    main()
