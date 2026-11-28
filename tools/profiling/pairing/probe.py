#!/usr/bin/env python3
"""The pairing pass's measurements, on Windows: a sweep over worker counts, the few-owed path against the sorted path, the
pass's peak memory, the correctness oracle, and the paired runs that keep.py judges. It replaces the PowerShell scripts of
the same names (sweep.ps1, few_sweep.ps1, peak_mem.ps1, oracle.ps1, keep.ps1, cpu_load.ps1), which read the probe's output
with regular expressions. The probe prints one JSON object (crates/library/examples/pairs_probe.rs), decoded here into a
typed record: a missing key is an error, not a zero. CPU load and memory come from kernel32 and psapi through ctypes.

    python tools/profiling/pairing/probe.py sweep --catalog CAT [--workers 1,2,4,6,12] [--reps 4] [--owed all|N]
    python tools/profiling/pairing/probe.py few-sweep --catalog CAT --owed 1000,2000 [--workers 1,12] [--reps 4]
    python tools/profiling/pairing/probe.py peak-mem --catalog CAT [--owed 0,1,30000,all] [--reps 2] [--workers 12]
    python tools/profiling/pairing/probe.py oracle --catalog CAT --oracle PAIRS.txt
    python tools/profiling/pairing/probe.py keep --a PROBE_A --b PROBE_B --catalog CAT --out KEEP.csv [--pairs 6]

Every command takes --probe (default target/release/examples/pairs_probe.exe) and --slice and --cache-kib where the pass
takes them (0: the default). Each command's scratch folder (--work) is made fresh and removed only when it carries the
marker these commands write: a folder the caller named that lacks it is refused, not deleted. The catalog is only read:
every run is on a copy.
"""

import argparse
import contextlib
import csv
import ctypes
import json
import os
import re
import shutil
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time
from collections.abc import Iterator
from ctypes import wintypes
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from pgtools import REPO, WINDOWS, fail, remove_tree

HERE = Path(__file__).resolve().parent
SET_OWED = HERE / "set_owed.py"
DROP_OWED = HERE / "drop_owed_pairs.py"
KEEP_JUDGE = HERE / "keep.py"
MARKER = ".pairing-scratch"
# The probe's variables: each run sets the ones it needs, and no run inherits another's.
PROBE_VARS = ("PG_PROBE_KEEP_OWED", "PG_PROBE_SLICE", "PG_PROBE_CACHE_KIB", "PG_PROBE_FEW", "PG_PROBE_WORKERS")
TIMING_NAMES = ("load", "store", "join", "prepare", "sort", "scan", "starved", "paused", "write", "commit")
MB = 1024 * 1024
DEFAULT_PROBE = REPO / "target" / "release" / "examples" / ("pairs_probe.exe" if WINDOWS else "pairs_probe")


@dataclass(frozen=True)
class Settings:
    """The settings a probe run ran with (its `settings` object)."""

    workers: int
    slice_size: int
    cache_kib: int
    write: int
    load_parts: int | None
    few: int
    guard: bool


@dataclass(frozen=True)
class Probe:
    """One pairs_probe run: the owed count, what was paired, the wall clock, the CPU cycles (a count), the settings, and every
    part of the pass's timings in milliseconds."""

    owed: int
    files: int
    pairs: int
    complete: bool
    guarded: int
    seconds: float
    cycles: int
    settings: Settings
    timings_ms: dict[str, float]


def decode(text: str) -> Probe:
    """The probe's report, decoded. It is one JSON line; a key that is missing is refused by name."""
    lines = [line for line in text.splitlines() if line.strip()]
    if len(lines) != 1:
        fail(f"pairs_probe printed {len(lines)} lines, not its one JSON report")
    try:
        data = json.loads(lines[0])
    except ValueError as error:
        fail(f"pairs_probe's output is not JSON: {error}")

    def need(obj: object, key: str, where: str = "") -> object:
        if not isinstance(obj, dict) or key not in obj:
            fail(f"pairs_probe's report has no {where}{key}: the probe and this script disagree (pairs_probe.rs)")
        return obj[key]

    settings = need(data, "settings")
    timings = need(data, "timings_ms")
    load_parts = need(settings, "load_parts", "settings.")
    return Probe(
        owed=int(need(data, "owed")),
        files=int(need(data, "files")),
        pairs=int(need(data, "pairs")),
        complete=bool(need(data, "complete")),
        guarded=int(need(data, "guarded")),
        seconds=float(need(data, "seconds")),
        cycles=int(need(data, "cycles")),
        settings=Settings(
            workers=int(need(settings, "workers", "settings.")),
            slice_size=int(need(settings, "slice", "settings.")),
            cache_kib=int(need(settings, "cache_kib", "settings.")),
            write=int(need(settings, "write", "settings.")),
            load_parts=None if load_parts is None else int(load_parts),
            few=int(need(settings, "few", "settings.")),
            guard=bool(need(settings, "guard", "settings.")),
        ),
        timings_ms={name: float(need(timings, name, "timings_ms.")) for name in TIMING_NAMES},
    )


def probe_env(workers: int, *, keep: bool = False, slice_: int = 0, cache_kib: int = 0, few: str | None = None) -> dict[str, str]:
    """The environment of one probe run: this process's, without any probe variable, and the ones the run sets."""
    env = {name: value for name, value in os.environ.items() if name not in PROBE_VARS}
    if keep:
        env["PG_PROBE_KEEP_OWED"] = "1"
    if slice_ > 0:
        env["PG_PROBE_SLICE"] = str(slice_)
    if cache_kib > 0:
        env["PG_PROBE_CACHE_KIB"] = str(cache_kib)
    if few is not None:
        env["PG_PROBE_FEW"] = few
    env["PG_PROBE_WORKERS"] = str(workers)
    return env


def run_probe(probe: Path, folder: Path, env: dict[str, str]) -> Probe:
    """One probe run on `folder`. A failed run ends the program with its error."""
    result = subprocess.run([str(probe), str(folder)], env=env, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        fail(f"pairs_probe failed (exit {result.returncode}): {result.stderr.strip()}")
    return decode(result.stdout)


class Scratch:
    """A folder these commands own: made fresh for each run, and removed only when it carries the marker, so a folder the
    caller named (that lacks it) is refused, not deleted."""

    def __init__(self, path: Path) -> None:
        self.path = path

    def remove(self) -> None:
        if not self.path.exists():
            return
        if not (self.path / MARKER).is_file():
            fail(f"{self.path} is not a scratch folder of these scripts: name a folder that does not exist")
        remove_tree(self.path)

    def reset(self) -> None:
        self.remove()
        self.path.mkdir(parents=True)
        (self.path / MARKER).write_text("", encoding="utf-8")


def copy_catalog(catalog: Path, folder: Path) -> Path:
    """A fresh copy of the catalog in `folder` (the probe rewrites what is owed, so it runs on a copy only)."""
    db = folder / "catalog.sqlite"
    shutil.copyfile(catalog, db)
    for suffix in ("-wal", "-shm"):
        (folder / f"catalog.sqlite{suffix}").unlink(missing_ok=True)
    return db


def set_owed(db: Path, owed: str) -> None:
    """Makes exactly `owed` pictures owe their pairs (set_owed.py, which refuses a catalog of another schema)."""
    result = subprocess.run([sys.executable, "-I", str(SET_OWED), str(db), owed], capture_output=True, text=True, check=False)
    if result.returncode != 0:
        fail(f"set_owed.py failed (exit {result.returncode}) with {owed} owed: the run would not owe what it names")


def drop_owed(db: Path) -> str:
    """Deletes the pairs of the owed pictures, so the pass finds them owed again (drop_owed_pairs.py). Its report."""
    result = subprocess.run([sys.executable, "-I", str(DROP_OWED), str(db)], capture_output=True, text=True, check=False)
    if result.returncode != 0:
        fail(f"drop_owed_pairs.py failed (exit {result.returncode}) on {db.name}")
    return result.stdout.strip()


# ---- The machine: processor load and the probe's memory, through the Windows API (ctypes).


class FileTime(ctypes.Structure):
    _fields_ = [("low", wintypes.DWORD), ("high", wintypes.DWORD)]


class ProcessMemoryCounters(ctypes.Structure):
    """PROCESS_MEMORY_COUNTERS_EX: the working set and the commit (PrivateUsage) with their peaks."""

    _fields_ = [
        ("cb", wintypes.DWORD),
        ("PageFaultCount", wintypes.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
        ("PrivateUsage", ctypes.c_size_t),
    ]


PROCESS_QUERY_INFORMATION = 0x0400
PROCESS_VM_READ = 0x0010


def _windows_api() -> None:
    if not WINDOWS:
        fail("the pairing measurements run on Windows (the processor load and the memory are read through the Windows API)")


def system_times() -> tuple[int, int]:
    """The machine's idle time and its kernel plus user time since boot, in 100 ns (GetSystemTimes: the kernel time counts
    the idle time)."""
    _windows_api()
    idle, kernel, user = FileTime(), FileTime(), FileTime()
    if not ctypes.windll.kernel32.GetSystemTimes(ctypes.byref(idle), ctypes.byref(kernel), ctypes.byref(user)):
        fail(f"GetSystemTimes failed: {ctypes.WinError()}")

    def value(time_: FileTime) -> int:
        return (time_.high << 32) | time_.low

    return value(idle), value(kernel) + value(user)


def cpu_load(interval: float = 0.25) -> float:
    """The machine's processor load in percent over `interval` seconds, all processors together (the cpu column of every sweep,
    which the runs that start busy are left out by)."""
    idle_a, busy_a = system_times()
    time.sleep(interval)
    idle_b, busy_b = system_times()
    total = busy_b - busy_a
    return 100.0 * (total - (idle_b - idle_a)) / total if total > 0 else 0.0


def peak_memory(process: subprocess.Popen) -> tuple[int, int]:
    """The peak working set and the peak commit (private bytes) of a running process, sampled every 15 ms until it exits."""
    _windows_api()
    handle = ctypes.windll.kernel32.OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, process.pid)
    if not handle:
        fail(f"OpenProcess failed for pid {process.pid}: {ctypes.WinError()}")
    working, commit = 0, 0
    try:
        while process.poll() is None:
            counters = ProcessMemoryCounters()
            counters.cb = ctypes.sizeof(counters)
            if ctypes.windll.psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
                working = max(working, counters.PeakWorkingSetSize)
                commit = max(commit, counters.PrivateUsage)
            time.sleep(0.015)
    finally:
        ctypes.windll.kernel32.CloseHandle(handle)
    return working, commit


# ---- The commands.


def timings_text(probe: Probe) -> str:
    return ", ".join(f"{name} {probe.timings_ms[name]:.0f}" for name in TIMING_NAMES)


def sweep(args: argparse.Namespace) -> None:
    """Each worker count, interleaved over the reps, on a fresh copy each time, so a slow spell of the machine is spread over
    all of them. The medians are of the quiet runs: a run that started above 30% processor load is busy and left out."""
    scratch = Scratch(Path(args.work))
    scratch.reset()
    workers = [int(w) for w in args.workers.split(",")]
    runs: list[tuple[int, bool, Probe]] = []
    for rep in range(1, args.reps + 1):
        for count in workers:
            scratch.reset()
            db = copy_catalog(Path(args.catalog), scratch.path)
            keep = args.owed != "all"
            if keep:
                set_owed(db, args.owed)
            load = cpu_load()
            env = probe_env(count, keep=keep, slice_=args.slice, cache_kib=args.cache_kib)
            probe = run_probe(Path(args.probe), scratch.path, env)
            busy = load > 30
            runs.append((count, busy, probe))
            flag = " busy" if busy else ""
            print(f"rep {rep} workers {count} cpu {load:.0f}%{flag}: total {probe.seconds * 1000:.0f} ms, {timings_text(probe)}")
    scratch.remove()
    print("\nmedians (ms), runs that started busy left out:")
    for count in workers:
        quiet = [probe for run_workers, busy, probe in runs if run_workers == count and not busy]
        if not quiet:
            print(f"workers {count:2} (0 quiet runs): no median")
            continue
        parts = {"total": [p.seconds * 1000 for p in quiet]}
        for name in ("load", "join", "prepare", "sort", "scan", "write", "commit"):
            parts[name] = [p.timings_ms[name] for p in quiet]
        described = ", ".join(f"{name} {statistics.median(values):.0f}" for name, values in parts.items())
        print(f"workers {count:2} ({len(quiet)} quiet runs): {described}")


def few_sweep(args: argparse.Namespace) -> None:
    """The few-owed path (forced by PG_PROBE_FEW past any count) against the sorted path (PG_PROBE_FEW=0), alternating which
    runs first, on a copy of the catalog with that many owed each time. Prints the median join and cycles of each path."""
    scratch = Scratch(Path(args.work))
    scratch.reset()
    workers = [int(w) for w in args.workers.split(",")]
    owed_counts = args.owed.split(",")
    for count in workers:
        for owed in owed_counts:
            results: dict[str, list[tuple[float, float]]] = {"few": [], "sorted": []}
            for rep in range(1, args.reps + 1):
                order = ("few", "sorted") if rep % 2 else ("sorted", "few")
                for path in order:
                    scratch.reset()
                    db = copy_catalog(Path(args.catalog), scratch.path)
                    set_owed(db, owed)
                    few = "1000000000" if path == "few" else "0"
                    probe = run_probe(Path(args.probe), scratch.path, probe_env(count, keep=True, few=few))
                    results[path].append((probe.timings_ms["join"], probe.cycles / 1e6))
            cpu = cpu_load()
            few, sorted_ = results["few"], results["sorted"]
            print(
                f"{count:2} workers {owed:>6} owed: "
                f"few join {statistics.median(j for j, _ in few):5.0f} ms {statistics.median(c for _, c in few):6.0f} M | "
                f"sorted join {statistics.median(j for j, _ in sorted_):5.0f} ms "
                f"{statistics.median(c for _, c in sorted_):6.0f} M | cpu {cpu:.0f}%"
            )
    scratch.remove()


def peak_mem(args: argparse.Namespace) -> None:
    """The peak working set and the peak commit of the probe for each owed count, sampled while the probe runs."""
    scratch = Scratch(Path(args.work))
    scratch.reset()
    for rep in range(1, args.reps + 1):
        for owed in args.owed.split(","):
            scratch.reset()
            db = copy_catalog(Path(args.catalog), scratch.path)
            keep = owed != "all"
            if keep:
                set_owed(db, owed)
            env = probe_env(args.workers, keep=keep, slice_=args.slice, cache_kib=args.cache_kib)
            out = scratch.path / "probe.out"
            with out.open("w", encoding="utf-8") as stdout:
                process = subprocess.Popen([str(Path(args.probe)), str(scratch.path)], env=env, stdout=stdout)
                working, commit = peak_memory(process)
                process.wait()
            probe = decode(out.read_text(encoding="utf-8"))
            print(
                f"{owed:>6} owed rep {rep}: peak working set {working / MB:6,.0f} MB, peak commit {commit / MB:6,.0f} MB :: "
                f"pass {probe.seconds:.3f} s, {probe.pairs} pairs"
            )
    scratch.remove()


ORACLE_CASES = [
    ("all owed, one slice", "all", 0, 12),
    ("all owed, slices of 50000 (write overlap)", "all", 50000, 12),
    ("all owed, one worker", "all", 0, 1),
    ("300 owed (few-owed path)", "300", 0, 12),
    ("3000 owed (sorted path at 12)", "3000", 0, 12),
    ("3000 owed (sorted path at 1)", "3000", 0, 1),
    ("30000 owed (sorted path)", "30000", 0, 12),
]


def compare_with_oracle(db: Path, oracle: Path) -> tuple[bool, int, int, int]:
    """Whether the catalog's pdq_pairs are the oracle's, line by line (`a b distance`, in (a, b) order), and how many pictures
    still owe their pairs. Returns (identical, pairs, oracle's pairs, owed left)."""
    con = sqlite3.connect(db)
    try:
        got = [f"{a} {b} {d}" for a, b, d in con.execute("SELECT a, b, distance FROM pdq_pairs ORDER BY a, b")]
        owed = int(con.execute("SELECT count(*) FROM pairs_owed").fetchone()[0])
    finally:
        con.close()
    want = [line for line in oracle.read_text(encoding="utf-8").split("\n") if line]
    return got == want, len(got), len(want), owed


def oracle(args: argparse.Namespace) -> None:
    """Every path the pass must keep, each on a fresh copy, against the oracle's pairs. A case passes when the pairs are identical
    and nothing is left owed. The oracle is what `SELECT a, b, distance FROM pdq_pairs ORDER BY a, b` gives on a catalog the
    reference build paired."""
    scratch = Scratch(Path(args.work))
    failed = 0
    for name, owed, slice_, workers in ORACLE_CASES:
        scratch.reset()
        db = copy_catalog(Path(args.catalog), scratch.path)
        dropped = ""
        if owed != "all":
            set_owed(db, owed)
            dropped = drop_owed(db)
        probe = run_probe(Path(args.probe), scratch.path, probe_env(workers, keep=owed != "all", slice_=slice_))
        identical, pairs, wanted, left = compare_with_oracle(db, Path(args.oracle))
        if not identical or left:
            failed += 1
        print(f"{name}: {dropped} | pairs {pairs} oracle {wanted} identical {identical} still owed {left}")
        print(f"    in {probe.seconds:.3f} s, {timings_text(probe)} ms")
    scratch.remove()
    if failed:
        fail(f"{failed} of {len(ORACLE_CASES)} cases differ from the oracle")
    print(f"all {len(ORACLE_CASES)} cases identical")


# ---- The paired keep runs (keep.py judges their CSV).

WORKLOAD = re.compile(r"(all|few(\d+)|slices4)-w(\d+)")
DEFAULT_WORKLOADS = ["all-w1", "all-w12", "few300-w1", "few300-w12", "few3000-w1", "few3000-w12", "slices4-w12"]
KEEP_PARTS = ("load", "store", "join", "prepare", "sort", "scan", "write", "commit")


@contextlib.contextmanager
def turbo_off(enabled: bool) -> Iterator[None]:
    """The power plan's maximum processor state at 99% while the paired runs measure, so the clock does not move with the other
    processes' load. The plan's own values are read first and restored however the runs end."""
    if not enabled:
        yield
        return
    query = subprocess.run(
        ["powercfg", "/query", "scheme_current", "sub_processor", "PROCTHROTTLEMAX"], capture_output=True, text=True, check=True
    ).stdout
    values = [int(hex_value, 16) for hex_value in re.findall(r"0x([0-9a-fA-F]{8})\s*$", query, re.MULTILINE)]
    ac, dc = values[-2], values[-1]  # the last two: the AC and the DC index, in that order
    set_throttle(99, 99)
    try:
        yield
    finally:
        set_throttle(ac, dc)


def set_throttle(ac: int, dc: int) -> None:
    for kind, value in (("acvalueindex", ac), ("dcvalueindex", dc)):
        subprocess.run(["powercfg", f"/set{kind}", "scheme_current", "sub_processor", "PROCTHROTTLEMAX", str(value)], check=True)
    subprocess.run(["powercfg", "/setactive", "scheme_current"], check=True)


def measures(probe: Probe) -> dict[str, int]:
    """One run's measures, as keep.py reads them: the pass in milliseconds, its parts in milliseconds, and the cycles in
    millions (whole numbers)."""
    row = {"pass": round(probe.seconds * 1000)}
    for name in KEEP_PARTS:
        row[name] = round(probe.timings_ms[name])
    row["cycles"] = round(probe.cycles / 1e6)
    return row


def keep(args: argparse.Namespace) -> None:
    """Paired runs of two probe builds (A and B, the same file for the switches compared inside one binary): each pair runs one
    workload on both, the order alternating, each on a fresh copy. With --repeat above 1, each build runs that many times in its
    turn and each measure keeps its least value (another process can only add to a run's time). The CSV is what keep.py
    judges, which this runs last."""
    base = Scratch(Path(args.work))
    base.reset()
    catalogs = {"A": Path(args.catalog), "B": Path(args.catalog_b or args.catalog)}
    templates: dict[tuple[str, str], Path] = {}
    for workload in args.workloads:
        match = WORKLOAD.fullmatch(workload)
        if match is None:
            fail(f"unknown workload {workload}")
        if match[2]:
            for build in ("A", "B"):
                if (build, match[2]) not in templates:
                    folder = base.path / f"owed{match[2]}{build}"
                    folder.mkdir()
                    db = copy_catalog(catalogs[build], folder)
                    set_owed(db, match[2])
                    drop_owed(db)
                    templates[(build, match[2])] = db
    if args.repeat < 1:
        fail("--repeat wants at least 1")
    run = Scratch(base.path / "run")
    env_for = {"A": parse_env(args.env_a), "B": parse_env(args.env_b)}
    exes = {"A": Path(args.a), "B": Path(args.b)}
    rows: list[dict[str, object]] = []
    with turbo_off(not args.keep_turbo):
        for pair in range(args.pairs):
            for workload in args.workloads:
                match = WORKLOAD.fullmatch(workload)
                if match is None:
                    fail(f"unknown workload {workload}")
                kind, owed, threads = match.groups()
                order = ("A", "B") if pair % 2 == 0 else ("B", "A")
                for build in order:
                    runs: list[dict[str, int]] = []
                    busiest, pairs_found = 0.0, 0
                    for _ in range(args.repeat):
                        run.reset()
                        source = templates[(build, owed)] if owed else catalogs[build]
                        copy_catalog_file(source, run.path)
                        busiest = max(busiest, cpu_load())
                        env = probe_env(int(threads), keep=bool(owed), slice_=50000 if kind == "slices4" else 0)
                        env.update(env_for[build])
                        probe = run_probe(exes[build], run.path, env)
                        pairs_found = probe.pairs
                        runs.append(measures(probe))
                    # Another process can only add to a run's time, so each measure keeps its least value.
                    best = {name: min(one[name] for one in runs) for name in runs[0]}
                    row: dict[str, object] = {"pair": pair, "workload": workload, "build": build}
                    row.update(cpu=busiest, pairs=pairs_found, **best)
                    rows.append(row)
                    print(
                        f"{pair} {workload} {build} cpu {busiest:.0f}%: pass {best['pass']} ms, "
                        f"cycles {best['cycles']} M, {pairs_found} pairs"
                    )
            write_rows(Path(args.out), rows)  # after each pair, as the scripts this replaces did
    base.remove()
    margin = "0.01" if args.rule == "margin" else "0.10"
    judged = subprocess.run(
        [sys.executable, "-I", str(KEEP_JUDGE), args.out, "--part", "time", "--rule", args.rule, "--margin", margin], check=False
    )
    sys.exit(judged.returncode)


def copy_catalog_file(source: Path, folder: Path) -> None:
    """The source catalog (a template's, or a build's own) copied into the run folder as its catalog.sqlite."""
    shutil.copyfile(source if source.is_file() else source / "catalog.sqlite", folder / "catalog.sqlite")


def parse_env(pairs: list[str]) -> dict[str, str]:
    """`NAME=VALUE` switches for one build's runs."""
    out = {}
    for pair in pairs:
        name, sep, value = pair.partition("=")
        if not sep or not name:
            fail(f"--env wants NAME=VALUE, got {pair!r}")
        out[name] = value
    return out


def write_rows(path: Path, rows: list[dict[str, object]]) -> None:
    """The CSV keep.py reads: one row per pair, workload and build, with the measures of the least run."""
    with path.open("w", encoding="utf-8", newline="") as file:
        writer = csv.DictWriter(file, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)


def main() -> None:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)

    def common(p: argparse.ArgumentParser, work: str) -> None:
        p.add_argument("--probe", type=Path, default=DEFAULT_PROBE, help="pairs_probe (a release build)")
        p.add_argument("--work", default=str(Path(tempfile.gettempdir()) / work), help="a scratch folder these commands own")

    p = sub.add_parser("sweep", help="the pass's wall clock per worker count")
    common(p, "pg_pairing_sweep")
    p.add_argument("--catalog", required=True)
    p.add_argument("--workers", default="1,2,4,6,12")
    p.add_argument("--reps", type=int, default=4)
    p.add_argument("--owed", default="all", help="all, or the number of pictures that owe their pairs")
    p.add_argument("--slice", type=int, default=0)
    p.add_argument("--cache-kib", type=int, default=0)
    p.set_defaults(run=sweep)

    p = sub.add_parser("few-sweep", help="the few-owed path against the sorted path, by owed count")
    common(p, "pg_pairing_few")
    p.add_argument("--catalog", required=True)
    p.add_argument("--workers", default="1,12")
    p.add_argument("--owed", required=True, help="the owed counts, comma-separated")
    p.add_argument("--reps", type=int, default=4)
    p.set_defaults(run=few_sweep)

    p = sub.add_parser("peak-mem", help="the peak working set and commit, by owed count")
    common(p, "pg_pairing_mem")
    p.add_argument("--catalog", required=True)
    p.add_argument("--owed", default="0,1,30000,all")
    p.add_argument("--reps", type=int, default=2)
    p.add_argument("--workers", type=int, default=12)
    p.add_argument("--slice", type=int, default=0)
    p.add_argument("--cache-kib", type=int, default=0)
    p.set_defaults(run=peak_mem)

    p = sub.add_parser("oracle", help="every path of the pass against the reference pairs")
    common(p, "pg_pairing_oracle")
    p.add_argument("--catalog", required=True)
    p.add_argument("--oracle", required=True, help="one pair per line: `a b distance`, in (a, b) order")
    p.set_defaults(run=oracle)

    p = sub.add_parser("keep", help="paired runs of two builds, judged by keep.py")
    common(p, "pg_pairing_keep")
    p.add_argument("--a", required=True, type=Path, help="pairs_probe, build A")
    p.add_argument("--b", required=True, type=Path, help="pairs_probe, build B")
    p.add_argument("--catalog", required=True)
    p.add_argument("--catalog-b", default="", help="B's catalog when its schema is newer (a migration)")
    p.add_argument("--out", required=True, help="the CSV to write")
    p.add_argument("--pairs", type=int, default=6)
    p.add_argument("--repeat", type=int, default=1)
    p.add_argument("--keep-turbo", action="store_true", help="leave the processor's maximum state as it is")
    p.add_argument("--rule", choices=("bounded", "no-loss", "margin"), default="bounded")
    p.add_argument("--workloads", nargs="+", default=DEFAULT_WORKLOADS)
    p.add_argument("--env-a", action="append", default=[], metavar="NAME=VALUE")
    p.add_argument("--env-b", action="append", default=[], metavar="NAME=VALUE")
    p.set_defaults(run=keep)

    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()
