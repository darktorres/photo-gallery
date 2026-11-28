"""checkpoint.py: the torn-line rule, the run-identity header and the resume. Stdlib unittest, no GPU:

python -m unittest discover -s eval -p 'test_*.py'
"""

import json
import tempfile
import unittest
from pathlib import Path

from checkpoint import Checkpoint, append_jsonl, read_jsonl, run_identity


class TornRowTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.path = Path(self.tmp.name) / "run.partial.jsonl"
        self.identity = run_identity([["a.jpg", "b.jpg"]], model="m")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_the_header_is_the_first_line_of_a_new_file(self) -> None:
        Checkpoint(self.path, self.identity)
        first = json.loads(self.path.read_bytes().split(b"\n", 1)[0])
        self.assertEqual(first, {"identity": self.identity})

    def test_a_truncation_at_every_byte_of_the_last_row_leaves_only_the_complete_rows(self) -> None:
        ck = Checkpoint(self.path, self.identity)
        ck.add({"id": 0, "decision": "match"})
        ck.add({"id": 1, "decision": "unrelated", "similarity": 0.5})
        full = self.path.read_bytes()
        last_start = full.rfind(b"\n", 0, len(full) - 1) + 1
        for cut in range(last_start, len(full)):  # every byte of the last row, short of its newline
            self.path.write_bytes(full[:cut])
            rows = read_jsonl(self.path)
            self.assertEqual(rows, [{"identity": self.identity}, {"id": 0, "decision": "match"}], f"cut at {cut}")
            resumed = Checkpoint(self.path, self.identity)
            self.assertIsNone(resumed.done(1), f"cut at {cut}: the torn row must run again")
            self.assertEqual(resumed.done(0), {"id": 0, "decision": "match"})

    def test_a_torn_tail_is_cut_off_before_the_next_row(self) -> None:
        ck = Checkpoint(self.path, self.identity)
        ck.add({"id": 0})
        self.path.write_bytes(self.path.read_bytes() + b'{"id": 1, "deci')
        resumed = Checkpoint(self.path, self.identity)
        resumed.add({"id": 1, "decision": "match"})
        lines = self.path.read_bytes().split(b"\n")
        self.assertEqual(lines[-1], b"")  # the file ends in a newline
        self.assertEqual(read_jsonl(self.path)[-1], {"id": 1, "decision": "match"})
        self.assertEqual(len(read_jsonl(self.path)), 3)  # header, row 0, row 1: no garbage line left behind

    def test_append_to_a_file_with_no_complete_line_starts_it_fresh(self) -> None:
        self.path.write_bytes(b'{"identity": "x"')  # only a torn header
        Checkpoint(self.path, self.identity)
        self.assertEqual(read_jsonl(self.path), [{"identity": self.identity}])

    def test_append_jsonl_and_read_jsonl_round_trip_without_a_checkpoint(self) -> None:
        append_jsonl(self.path, [{"name": "x", "error": None}])
        append_jsonl(self.path, [{"name": "y"}])
        self.assertEqual(read_jsonl(self.path), [{"name": "x", "error": None}, {"name": "y"}])


class IdentityTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.path = Path(self.tmp.name) / "run.partial.jsonl"

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_a_resume_under_another_identity_exits_naming_the_file(self) -> None:
        Checkpoint(self.path, run_identity(["a"], floor=0.4))
        with self.assertRaises(SystemExit) as caught:
            Checkpoint(self.path, run_identity(["a"], floor=0.5))
        self.assertIn(str(self.path), str(caught.exception))

    def test_a_resume_under_another_pair_list_exits(self) -> None:
        Checkpoint(self.path, run_identity(["a", "b"], floor=0.4))
        with self.assertRaises(SystemExit):
            Checkpoint(self.path, run_identity(["a", "c"], floor=0.4))

    def test_the_same_identity_resumes_its_rows(self) -> None:
        identity = run_identity(["a", "b"], floor=0.4)
        Checkpoint(self.path, identity).add({"id": 7, "decision": "match"})
        resumed = Checkpoint(self.path, identity)
        self.assertEqual(resumed.done(7), {"id": 7, "decision": "match"})

    def test_the_identity_depends_on_the_order_of_the_items_and_on_every_option(self) -> None:
        base = run_identity(["a", "b"], floor=0.4, rotations="none")
        self.assertNotEqual(base, run_identity(["b", "a"], floor=0.4, rotations="none"))
        self.assertNotEqual(base, run_identity(["a", "b"], floor=0.5, rotations="none"))
        self.assertNotEqual(base, run_identity(["a", "b"], floor=0.4, rotations="90"))


if __name__ == "__main__":
    unittest.main()
