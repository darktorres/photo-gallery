"""The catalog benches' thumbnail cache copy (tools/profiling/bench_data.py, RV-0967): every table of the source is copied
except its JPEGs, so a table the cache gains is never left out of the bench data."""

import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "profiling"))

import bench_data

# Each table of the thumbnail cache, with a row in it (`data` holds the JPEG).
TABLES = {
    "entries": "(id INTEGER PRIMARY KEY, file_id INTEGER, height INTEGER)",
    "data": "(id INTEGER PRIMARY KEY, jpeg BLOB)",
    "totals": "(id INTEGER PRIMARY KEY, bytes INTEGER)",
    "limits": "(id INTEGER PRIMARY KEY, cap INTEGER)",
    "meta": "(key TEXT PRIMARY KEY, value)",
    "checked": "(file_id INTEGER, height INTEGER)",
    "checkpoints": "(height INTEGER PRIMARY KEY, file_id INTEGER)",
}


def make_source(path: Path) -> None:
    conn = sqlite3.connect(path)
    for name, columns in TABLES.items():
        conn.execute(f"CREATE TABLE {name} {columns}")
    conn.execute("INSERT INTO entries VALUES (1, 7, 100)")
    conn.execute("INSERT INTO data VALUES (1, x'FFD8FF')")
    conn.execute("INSERT INTO totals VALUES (1, 3)")
    conn.execute("INSERT INTO limits VALUES (1, 1000)")
    conn.execute("INSERT INTO meta VALUES ('catalog', 'test')")
    conn.execute("INSERT INTO checked VALUES (7, 100)")
    conn.execute("INSERT INTO checkpoints VALUES (100, 7)")
    conn.execute("PRAGMA user_version = 3")
    conn.commit()
    conn.close()


class SlimCache(unittest.TestCase):
    def test_every_table_but_the_jpegs_is_copied(self):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder, "source.sqlite")
            out = Path(folder, "out.sqlite")
            make_source(source)
            bench_data.slim_cache(source, out)
            conn = sqlite3.connect(out)
            for name in TABLES:
                rows = conn.execute(f"SELECT * FROM {name}").fetchall()  # noqa: S608 (fixed table names)
                if name == "data":
                    self.assertEqual(rows, [], "the JPEGs are not copied")
                else:
                    self.assertTrue(rows, f"{name} has no rows in the copy")
            self.assertEqual(conn.execute("SELECT height, file_id FROM checkpoints").fetchall(), [(100, 7)])
            self.assertEqual(conn.execute("PRAGMA user_version").fetchone()[0], 3)
            conn.close()


if __name__ == "__main__":
    unittest.main()
