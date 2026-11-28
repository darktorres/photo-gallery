"""The pairing probe's report and scratch rules (tools/profiling/pairing/probe.py): the one JSON line is decoded into a typed
record, a missing key is refused by name, each run sets only its own probe switches, and a scratch folder is removed only
when it carries the marker. The Windows measurements (ctypes) are not run here."""

import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent / "profiling" / "pairing"))

import probe

TIMINGS = {name: float(index) for index, name in enumerate(probe.TIMING_NAMES, 1)}


def report(**changes) -> str:
    """One probe report, as pairs_probe.rs prints it, with the given top-level keys replaced or removed (None removes)."""
    data = {
        "owed": 10,
        "files": 10,
        "pairs": 42,
        "complete": True,
        "guarded": 0,
        "seconds": 1.5,
        "cycles": 123_000_000,
        "settings": {
            "workers": 4,
            "slice": 200000,
            "cache_kib": 0,
            "write": 1000,
            "load_parts": None,
            "few": 125,
            "guard": False,
        },
        "timings_ms": dict(TIMINGS),
    }
    for key, value in changes.items():
        if value is None:
            data.pop(key, None)
        else:
            data[key] = value
    return json.dumps(data) + "\n"


class Decode(unittest.TestCase):
    def test_the_report_is_decoded_into_the_typed_record(self):
        probed = probe.decode(report())
        self.assertEqual((probed.owed, probed.pairs, probed.cycles), (10, 42, 123_000_000))
        self.assertEqual(probed.settings.workers, 4)
        self.assertIsNone(probed.settings.load_parts)
        self.assertEqual(probed.timings_ms["join"], TIMINGS["join"])
        self.assertEqual(set(probed.timings_ms), set(probe.TIMING_NAMES))

    def test_a_missing_top_level_key_is_refused_by_name(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            probe.decode(report(cycles=None))
        self.assertIn("no cycles", err.getvalue())

    def test_a_missing_timing_is_refused_by_name(self):
        data = json.loads(report())
        del data["timings_ms"]["scan"]
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            probe.decode(json.dumps(data))
        self.assertIn("timings_ms.scan", err.getvalue())

    def test_a_missing_setting_is_refused_by_name(self):
        data = json.loads(report())
        del data["settings"]["few"]
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            probe.decode(json.dumps(data))
        self.assertIn("settings.few", err.getvalue())

    def test_more_than_one_line_is_refused(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            probe.decode(report() + report())
        self.assertIn("not its one JSON report", err.getvalue())


class ProbeEnvironment(unittest.TestCase):
    def test_a_run_sets_only_its_own_switches(self):
        inherited = {"PG_PROBE_KEEP_OWED": "1", "PG_PROBE_SLICE": "9", "PG_PROBE_FEW": "5", "PATH": "/bin"}
        with mock.patch.dict(os.environ, inherited, clear=True):
            env = probe.probe_env(12, keep=True, slice_=50000)
        self.assertEqual(env["PG_PROBE_WORKERS"], "12")
        self.assertEqual(env["PG_PROBE_KEEP_OWED"], "1")
        self.assertEqual(env["PG_PROBE_SLICE"], "50000")
        self.assertNotIn("PG_PROBE_FEW", env, "a variable the run does not set is not inherited")
        self.assertNotIn("PG_PROBE_CACHE_KIB", env)
        self.assertEqual(env["PATH"], "/bin")

    def test_zero_means_the_default_and_is_not_set(self):
        with mock.patch.dict(os.environ, {}, clear=True):
            env = probe.probe_env(1)
        self.assertNotIn("PG_PROBE_SLICE", env)
        self.assertNotIn("PG_PROBE_KEEP_OWED", env)


class Scratch(unittest.TestCase):
    def test_a_marked_folder_is_made_fresh_and_removed(self):
        with tempfile.TemporaryDirectory() as folder:
            scratch = probe.Scratch(Path(folder) / "work")
            scratch.reset()
            (scratch.path / "old.txt").write_text("x", encoding="utf-8")
            scratch.reset()
            self.assertEqual(sorted(p.name for p in scratch.path.iterdir()), [probe.MARKER])
            scratch.remove()
            self.assertFalse(scratch.path.exists())

    def test_an_unmarked_folder_is_refused_not_deleted(self):
        with tempfile.TemporaryDirectory() as folder:
            named = Path(folder) / "theirs"
            named.mkdir()
            (named / "keep.txt").write_text("x", encoding="utf-8")
            err = io.StringIO()
            with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
                probe.Scratch(named).reset()
            self.assertTrue((named / "keep.txt").is_file())
            self.assertIn("not a scratch folder", err.getvalue())


class Keep(unittest.TestCase):
    def test_the_measures_are_the_keep_csv_columns(self):
        measured = probe.measures(probe.decode(report()))
        self.assertEqual(list(measured), ["pass", *probe.KEEP_PARTS, "cycles"])
        self.assertEqual(measured["pass"], 1500)
        self.assertEqual(measured["cycles"], 123)

    def test_a_probe_switch_pair_is_parsed(self):
        self.assertEqual(probe.parse_env(["PG_X=1", "PG_Y=a=b"]), {"PG_X": "1", "PG_Y": "a=b"})


if __name__ == "__main__":
    unittest.main()
