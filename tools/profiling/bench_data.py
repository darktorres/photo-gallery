"""Prepare the catalog benches' data (crates/bench/benches/ir/catalog.rs) from a catalog folder.

Writes OUT/LAYOUT/catalog.sqlite (VACUUM INTO: compact, consistent with the WAL) and OUT/LAYOUT/thumbs.sqlite (the
cache's schema, its application id, entries, totals, limits, meta and checked, without the JPEGs). An existing LAYOUT
folder is kept, so the data a baseline was measured on stays, unless --replace is given. The sources are opened
read-only.

The data must be made by the build the benches run against: a catalog or cache of another schema or mark is refused or
started over by the app's start (the bench's open refuses it). Before the first release the BENCH_LAYOUT name in
crates/bench/benches/ir/catalog.rs stays v1 (the rule is in crates/model/src/versions.rs): when the layout of the data
changes, the data is made again under the same name with --replace, and `just perf` copies the new data into the
container in place of the old (tools/profiling/bench.py compares the source's stamp).

    mkdir $PG_ROOT\\bench-data
    python tools/profiling/bench_data.py v1-windows-rules \\
        $PG_ROOT\\synthetic\\catalog-v1 $PG_ROOT\\bench-data

The large dataset (F0's `scan-walk`, `import-flush` and `inbox-refresh` benches) is made the same way, under its own
layout name ending in `-large` (`v1-windows-rules-large`), from `synthetic_library.py --profile large`
(200,000 files, 50,000 of them broken, so the import records 50,000 analysis failures):

    python tools/profiling/synthetic_library.py $PG_ROOT\\synthetic\\library-large --profile large
    cargo run -p pg-driver -- run --home $PG_ROOT\\synthetic\\home-large `
        --add $PG_ROOT\\synthetic\\library-large --passes scans,import,hashes,pairing
    cargo run -p pg-driver -- run --home $PG_ROOT\\synthetic\\home-large --height 256 --passes thumbs,placeholders
    mkdir $PG_ROOT\\bench-data
    python tools/profiling/bench_data.py v1-windows-rules-large \\
        $PG_ROOT\\synthetic\\home-large\\catalog $PG_ROOT\\bench-data

A `-large` layout also gets the failure ledger seeded (`seed_ledger`) to --ledger-rows rows (100,000 by default; 0 for
none; other layouts default to 0), counting the import's failures, on either side of the notifications migration:
F0's baseline is measured on the catalog the build before it made, and F1 on that catalog opened by the build after
it, so both have the same failures.

`just perf` (tools/linux.py) mounts the bench data folder into the container, which copies it to its own
volume before the benches run.
"""

import argparse
import shutil
import sqlite3
import sys
import uuid
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from pgtools import fail, register_catalog_functions

# The file in a layout's folder that names this making of its data (tools/profiling/bench.py reads it).
STAMP = "stamp.txt"
# The ledger rows a `-large` layout is seeded to, with the import's own failures counted.
LARGE_LEDGER_ROWS = 100_000
# The seeded rows' fixed fields: the same data on every run.
SEED_ERROR = "bench data: seeded failure"
SEED_FIRST_SEEN = 1_767_225_600  # 2026-01-01 UTC
# A pass's seeded rows (pass, error, first seen, pass, how many), for the files by id that have none of that pass: after
# the notifications' migration a row's `hidden` is its file's `missing`, and its `rotation` the file's `turns` (as the
# writers store it); before it there is no `hidden`, and the file's column was `rotation`.
SEED_AFTER = (
    "INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen, hidden)\n"
    "SELECT f.id, ?, f.mtime, f.size, f.turns, ?, 1, ?, f.missing FROM files f\n"
    "WHERE NOT EXISTS (SELECT 1 FROM file_failures x WHERE x.file_id = f.id AND x.pass = ?)\n"
    "ORDER BY f.id LIMIT ?"
)
SEED_BEFORE = (
    "INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen)\n"
    "SELECT f.id, ?, f.mtime, f.size, f.rotation, ?, 1, ? FROM files f\n"
    "WHERE NOT EXISTS (SELECT 1 FROM file_failures x WHERE x.file_id = f.id AND x.pass = ?)\n"
    "ORDER BY f.id LIMIT ?"
)


def read_only(path: Path) -> sqlite3.Connection:
    return sqlite3.connect(f"{path.resolve().as_uri()}?mode=ro", uri=True)


def slim_cache(source: Path, out: Path) -> None:
    """The cache without its `data` rows: what the pending check reads, and the file state the app checks on open. Every
    table but `data` is copied, whatever the schema holds (RV-0967: a list of them here left `checkpoints` out)."""
    src = read_only(source)
    schema = src.execute("SELECT type, sql FROM sqlite_schema WHERE sql IS NOT NULL").fetchall()
    tables = [
        name
        for (name,) in src.execute(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'data'"
        )
    ]
    user_version = src.execute("PRAGMA user_version").fetchone()[0]
    application_id = src.execute("PRAGMA application_id").fetchone()[0]
    src.close()

    # As a URI, so the source can be attached read-only.
    dst = sqlite3.connect(out.resolve().as_uri(), uri=True)
    dst.execute("PRAGMA auto_vacuum = INCREMENTAL")
    # Tables first, the data, then indexes and triggers (so the copy doesn't fire the totals' triggers).
    for kind in ("table", "data", "index", "trigger"):
        if kind == "data":
            dst.execute("ATTACH DATABASE ? AS src", (f"{source.resolve().as_uri()}?mode=ro",))
            for table in tables:
                dst.execute(f"INSERT INTO main.{table} SELECT * FROM src.{table}")  # noqa: S608 (fixed table names)
            dst.commit()
            dst.execute("DETACH DATABASE src")
            continue
        for type_, sql in schema:
            if type_ == kind:
                dst.execute(sql)
    dst.execute(f"PRAGMA application_id = {application_id}")
    dst.execute(f"PRAGMA user_version = {user_version}")
    dst.commit()
    dst.execute("VACUUM")
    dst.close()


def columns(conn: sqlite3.Connection, table: str) -> set[str]:
    return {row[1] for row in conn.execute(f"PRAGMA table_info({table})")}


def seed_ledger(catalog: Path, rows: int) -> None:
    """Tops the copy's failure ledger up to `rows` rows: the import's own (one per failed analysis) and then thumbs rows,
    then borders rows, for the files by id that have none of that pass. Each row records the file as it is (mtime, size,
    rotation) and the same error and first-seen time; the schema's own trigger stamps its serial, as the app's writes are.

    Both sides of the notifications' migration are seeded alike, so a comparison across it measures the same failures:
    after it (file_failures has `hidden`), the import's rows are in file_failures and each seeded row's `hidden` is the
    file's `missing`, as the schema keeps it for those passes; before it, the import's failures are its failed analyses
    (not in file_failures, which has no `hidden`), and they count toward `rows` the same. A catalog made before the
    migration and then opened by a build after it (which backfills the import's rows) has the same rows either way."""
    conn = sqlite3.connect(catalog)
    # The VACUUM below remakes the name index, which is on the catalog's function.
    register_catalog_functions(conn)
    ledger = columns(conn, "file_failures")
    after = "hidden" in ledger
    have = conn.execute("SELECT count(*) FROM file_failures").fetchone()[0]
    if not after:
        have += conn.execute("SELECT count(*) FROM analysis WHERE error IS NOT NULL").fetchone()[0]
    files = conn.execute("SELECT count(*) FROM files").fetchone()[0]
    seed = SEED_AFTER if after else SEED_BEFORE
    for pass_ in ("thumbs", "borders"):
        wanted = rows - have
        if wanted <= 0:
            break
        conn.execute(seed, (pass_, SEED_ERROR, SEED_FIRST_SEEN, pass_, wanted))
        have += conn.execute("SELECT changes()").fetchone()[0]
    conn.commit()
    by_pass = conn.execute("SELECT pass, count(*) FROM file_failures GROUP BY pass ORDER BY pass").fetchall()
    conn.execute("VACUUM")
    conn.close()
    shown = ", ".join(f"{name} {count}" for name, count in by_pass)
    where = "file_failures" if after else "file_failures and the failed analyses (before the migration)"
    print(f"{catalog}: {have} ledger rows over {files} files, in {where}: {shown}")
    if have < rows:
        print(f"{catalog}: only {have} of the {rows} ledger rows asked for fit (two passes per file)", file=sys.stderr)


def main() -> int:
    ap = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    ap.add_argument("layout", help="the catalog layout's name, as the bench's BENCH_LAYOUT constant has it")
    ap.add_argument("catalog_dir", type=Path, help="the folder with catalog.sqlite and thumbs.sqlite")
    ap.add_argument("out", type=Path, help="where the layouts' folders go")
    ap.add_argument(
        "--ledger-rows",
        type=int,
        help=f"seed file_failures to this many rows (default {LARGE_LEDGER_ROWS:,} for a -large layout, else 0)",
    )
    ap.add_argument(
        "--replace",
        action="store_true",
        help="make the layout again over an existing folder (its data changed; a baseline measured on it is stale)",
    )
    args = ap.parse_args()
    ledger_rows = args.ledger_rows
    if ledger_rows is None:
        ledger_rows = LARGE_LEDGER_ROWS if args.layout.endswith("-large") else 0

    target = args.out / args.layout
    if target.exists():
        if not args.replace:
            fail(f"{target} exists: a baseline may have been measured on it; --replace makes it again")
        shutil.rmtree(target)
    target.mkdir(parents=True)

    src = read_only(args.catalog_dir / "catalog.sqlite")
    # VACUUM INTO makes the copy's indexes, the name index among them, which is on the catalog's function.
    register_catalog_functions(src)
    src.execute("VACUUM INTO ?", (str(target / "catalog.sqlite"),))
    src.close()
    if ledger_rows > 0:
        seed_ledger(target / "catalog.sqlite", ledger_rows)
    slim_cache(args.catalog_dir / "thumbs.sqlite", target / "thumbs.sqlite")
    # The data's identity, which the container's copy is checked against (tools/profiling/bench.py): a layout made again
    # under the same name has another.
    (target / STAMP).write_text(f"{uuid.uuid4().hex}\n", encoding="utf-8")

    for name in ("catalog.sqlite", "thumbs.sqlite"):
        print(f"{target / name}: {(target / name).stat().st_size / 1e6:.1f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
