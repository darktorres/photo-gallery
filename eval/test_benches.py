"""The benches' pure helpers: bench_hdd's `--dense` blocks and bench_ann's `rerank` with its `-1` padding. Stdlib unittest,
as test_viewer.py:

    python -m unittest discover -s eval -p 'test_*.py'

common.py resolves the work folders when it loads, so the environment is set first, to temp folders.
"""

import contextlib
import io
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

_ROOT = Path(tempfile.mkdtemp(prefix="bench-test-"))
os.environ["PG_ROOT"] = str(_ROOT)
os.environ["PG_DATA_ROOT"] = str(_ROOT / "data")
os.environ["PG_WORK_DIR"] = str(_ROOT / "runs" / "eval")
os.environ["PG_CACHE_DIR"] = str(_ROOT / "cache")

import numpy as np  # noqa: E402 (after the environment above)

try:
    import bench_ann
    import bench_hdd
finally:
    # common.py keeps the folders this module set. Drop it from the import cache, so a test module that imports it next
    # (test_viewer, which sets its own folders) gets a fresh one, even when an import above fails. The benches keep the
    # module they were given.
    sys.modules.pop("common", None)

ORDERS = ["path", "mft", "lcn", "random", "path_qd8", "lcn_qd8"]


class DenseSamples(unittest.TestCase):
    def test_blocks_are_consecutive_and_disjoint(self):
        files = [f"f{i:02}" for i in range(14)]  # 14 // 6 = 2 per step, two files to spare
        samples = bench_hdd.dense_samples(files, ORDERS, 2)
        self.assertEqual(list(samples), ORDERS)
        blocks = list(samples.values())
        self.assertTrue(all(len(b) == 2 for b in blocks))
        self.assertEqual(len({p for b in blocks for p in b}), 12, "the blocks overlap")
        self.assertEqual(blocks[0], ["f00", "f01"])
        self.assertEqual(blocks[1], ["f02", "f03"])
        self.assertEqual(blocks[5], ["f10", "f11"])

    def test_too_few_files_is_refused_with_the_count(self):
        files = [f"f{i}" for i in range(11)]
        with self.assertRaises(ValueError) as cm:
            bench_hdd.dense_samples(files, ORDERS, 2)
        # The counts, not the sentence around them: the refusal names what is needed and what was found.
        self.assertIn("needs 12 files", str(cm.exception))
        self.assertIn("11 found", str(cm.exception))

    def test_exactly_enough_files_is_accepted(self):
        files = [f"f{i}" for i in range(12)]
        samples = bench_hdd.dense_samples(files, ORDERS, 2)
        self.assertEqual(sum(len(b) for b in samples.values()), 12)


class Rerank(unittest.TestCase):
    def setUp(self):
        # Four unit-ish vectors; the query is [1, 0].
        self.base = np.array([[1, 0], [0, 1], [0.6, 0.8], [-1, 0]], dtype=np.float16)
        self.q = np.array([[1, 0]], dtype=np.float32)

    def test_candidates_are_ranked_by_exact_cosine_and_padded(self):
        out = bench_ann.rerank(self.base, self.q, np.array([[0, 1, 2, -1]]))
        self.assertEqual(out.shape, (1, bench_ann.K))
        self.assertEqual(out[0, :3].tolist(), [0, 2, 1])
        self.assertEqual(out[0, 3:].tolist(), [-1] * (bench_ann.K - 3))

    def test_no_candidates_is_all_padding(self):
        out = bench_ann.rerank(self.base, self.q, np.array([[-1, -1]]))
        self.assertEqual(out.tolist(), [[-1] * bench_ann.K])

    def test_the_top_k_are_kept_when_there_are_more(self):
        base = np.random.default_rng(0).standard_normal((40, 8)).astype(np.float16)
        q = np.random.default_rng(1).standard_normal((1, 8)).astype(np.float32)
        out = bench_ann.rerank(base, q, np.arange(40).reshape(1, 40))
        scores = base.astype(np.float32) @ q[0]
        self.assertEqual(out[0].tolist(), np.argsort(-scores)[: bench_ann.K].tolist())


class ImageReduceRuns(unittest.TestCase):
    """imagereduce_switch's pixel rule, and its run's per-file error rows. The run's process pool is swapped for threads,
    so the patched functions are seen; the module needs pyvips and the two folders its environment names."""

    @classmethod
    def setUpClass(cls):
        try:
            import pyvips  # noqa: F401
        except ImportError:
            raise unittest.SkipTest("pyvips is not installed (the eval venv has it)") from None
        os.environ.setdefault("PG_IMAGEREDUCE_VIPS_BIN", str(_ROOT / "vips"))
        os.environ.setdefault("PG_JPEGLI_BUILD", str(_ROOT / "jpegli"))
        sys.path.insert(0, str(Path(__file__).resolve().parent / "jpeg-decoders"))
        import imagereduce_switch

        cls.s = imagereduce_switch

    def test_encoder_pixels_drops_the_alpha_band(self):
        import pyvips

        # Band values 10, 20, 30 and an opaque alpha of 255: an RGBA PNG, as a library file may be.
        rgba = (
            (pyvips.Image.black(8, 6, bands=3) + [10, 20, 30])  # noqa: RUF005 (pyvips's + adds per band; not a list)
            .cast("uchar")
            .bandjoin((pyvips.Image.black(8, 6) + 255).cast("uchar"))
        )
        px = self.s.encoder_pixels(rgba.pngsave_buffer())
        self.assertNotIsInstance(px, str)
        self.assertEqual((px.bands, px.width, px.height), (3, 8, 6))
        self.assertEqual(px.getpoint(0, 0), [10.0, 20.0, 30.0])

    def test_a_failing_file_is_its_own_error_row_and_the_run_goes_on(self):
        import csv
        from concurrent.futures import ThreadPoolExecutor
        from unittest import mock

        tmp = Path(tempfile.mkdtemp(prefix="isw-test-"))
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        files = [tmp / f"{name}.jpg" for name in ("a", "b", "c")]
        for f in files:
            f.write_bytes(b"not decoded: run_one is replaced")

        def fake_run_one(path, _tmp_root):
            if path.name == "b.jpg":
                raise RuntimeError("a worker failure outside run_one's expected errors")
            return {"path": str(path), "in_bytes": 1, "s_vips": 1.0}

        out = tmp / "library.csv"
        with (
            mock.patch.object(self.s, "population", lambda _which: files),
            mock.patch.object(self.s, "run_one", fake_run_one),
            mock.patch.object(self.s, "ProcessPoolExecutor", ThreadPoolExecutor),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.s.run("library", 0, 1, 2, out)
        rows = {Path(r["path"]).name: r for r in csv.DictReader(out.open(encoding="utf-8"))}
        self.assertEqual(sorted(rows), ["a.jpg", "b.jpg", "c.jpg"])
        self.assertIn("RuntimeError", rows["b.jpg"]["error"])
        self.assertEqual(rows["a.jpg"]["s_vips"], "1.0")
        self.assertEqual(rows["c.jpg"]["s_vips"], "1.0")
        self.assertFalse(out.with_name(out.name + ".partial.jsonl").exists())


# --- the lead's rows: quality, atomic writes, checkpoints, the golden draft rule, top-k, synth defaults, stdio ---

import ast  # noqa: E402
import csv  # noqa: E402
import json  # noqa: E402

from atomic import atomic_text, atomic_write  # noqa: E402
from checkpoint import IDENTITY_KEY, Checkpoint, append_jsonl, read_jsonl, run_identity  # noqa: E402
from common import ANALYSIS_DRAFT_SIDES, analysis_denom, jpeg_scale_denom  # noqa: E402
from edits import SYNTH_COUNT, SYNTH_SEED, synth_sample  # noqa: E402
from linear_resize import _check as _resize_check  # noqa: E402
from pdq import top_k  # noqa: E402
from quality import bytes_at_score  # noqa: E402
from stdio import use_utf8_output  # noqa: E402


def tearDownModule():
    shutil.rmtree(_ROOT, ignore_errors=True)  # this module's temp folders (the environment's roots above)


class SameQualityBytes(unittest.TestCase):
    """quality.bytes_at_score: log-linear in score, the edges, the flags, and a refused non-monotone sweep."""

    POINTS = ((0.5, 100.0), (0.9, 400.0))  # (score, bytes)

    def test_the_edges_are_the_sweep_points(self):
        self.assertEqual(bytes_at_score(self.POINTS, 0.5), (100.0, ""))
        self.assertEqual(bytes_at_score(self.POINTS, 0.9), (400.0, ""))

    def test_the_midpoint_is_the_geometric_mean(self):
        value, flag = bytes_at_score(self.POINTS, 0.7)
        self.assertEqual(flag, "")
        self.assertAlmostEqual(value, 200.0)  # log(bytes) is linear in score: halfway is sqrt(100 * 400)

    def test_outside_the_sweep_the_flag_says_so(self):
        self.assertEqual(bytes_at_score(self.POINTS, 0.4), (100.0, "<"))
        self.assertEqual(bytes_at_score(self.POINTS, 0.95), (400.0, ">"))

    def test_no_points_and_a_single_point(self):
        self.assertEqual(bytes_at_score([], 0.5), (None, ""))
        self.assertEqual(bytes_at_score([(0.7, 250.0)], 0.7), (250.0, ""))

    def test_a_non_monotone_sweep_is_refused(self):
        with self.assertRaises(ValueError):
            bytes_at_score([(0.5, 400.0), (0.9, 100.0)], 0.7)


class AtomicWrites(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="atomic-test-", dir=_ROOT))

    def test_a_completed_write_replaces_the_target(self):
        target = self.dir / "out.txt"
        target.write_text("old", encoding="utf-8")
        atomic_text(target, "new")
        self.assertEqual(target.read_text(encoding="utf-8"), "new")
        self.assertEqual([p.name for p in self.dir.iterdir()], ["out.txt"])

    def test_an_interrupted_writer_leaves_the_old_file_and_no_temp(self):
        target = self.dir / "out.bin"
        target.write_bytes(b"old")

        def broken(f):
            f.write(b"half")
            raise OSError("interrupted")

        with self.assertRaises(OSError):
            atomic_write(target, broken)
        self.assertEqual(target.read_bytes(), b"old")
        self.assertEqual([p.name for p in self.dir.iterdir()], ["out.bin"])


class Checkpoints(unittest.TestCase):
    """checkpoint.py: the identity header, the torn-line rule (a row counts only when complete),
    and the cut-off of a torn tail."""

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="checkpoint-test-", dir=_ROOT))

    def test_identity_depends_on_the_items_order_and_the_options(self):
        a = run_identity([["x", 1], ["y", 2]], model="m", floor=0.4)
        self.assertEqual(a, run_identity([["x", 1], ["y", 2]], model="m", floor=0.4))
        self.assertNotEqual(a, run_identity([["y", 2], ["x", 1]], model="m", floor=0.4))
        self.assertNotEqual(a, run_identity([["x", 1], ["y", 2]], model="m", floor=0.5))

    def test_a_new_file_starts_with_its_identity_and_rows_resume(self):
        path = self.dir / "run.jsonl"
        Checkpoint(path, "id1").add({"id": "a", "v": 1.5})
        self.assertEqual(Checkpoint(path, "id1").done("a"), {"id": "a", "v": 1.5})
        self.assertEqual(read_jsonl(path)[0], {IDENTITY_KEY: "id1"})

    def test_a_different_identity_stops_naming_the_file(self):
        path = self.dir / "run.jsonl"
        Checkpoint(path, "id1").add({"id": "a"})
        with self.assertRaises(SystemExit) as cm:
            Checkpoint(path, "id2")
        self.assertIn(str(path), str(cm.exception))

    def test_a_torn_last_row_is_rerun_at_every_byte(self):
        """The last row cut at every byte before its newline is not done; the next append cuts the torn tail off, so the
        new row starts its own line and the torn row never appears among the rows."""
        first, last = {"id": "a"}, {"id": "b", "v": [1, 2, 3]}
        header = json.dumps({IDENTITY_KEY: "id1"}).encode() + b"\n"
        first_bytes = json.dumps(first).encode() + b"\n"
        last_bytes = json.dumps(last).encode() + b"\n"
        path = self.dir / "torn.jsonl"
        for cut in range(len(last_bytes)):
            path.write_bytes(header + first_bytes + last_bytes[:cut])
            cp = Checkpoint(path, "id1")
            self.assertEqual(cp.done("a"), first, f"cut at {cut}")
            self.assertIsNone(cp.done("b"), f"cut at {cut}")
            cp.add({"id": "c"})
            self.assertEqual([r.get("id") for r in read_jsonl(path)[1:]], ["a", "c"], f"cut at {cut}")

    def test_append_jsonl_starts_a_new_line_after_a_torn_tail(self):
        path = self.dir / "plain.jsonl"
        path.write_bytes(b'{"n": 1}\n{"n": 2')
        append_jsonl(path, [{"n": 3}])
        self.assertEqual(read_jsonl(path), [{"n": 1}, {"n": 3}])


class Golden(unittest.TestCase):
    """common.jpeg_scale_denom (the Python copy of pg-model's draft rule) against the golden table both sides read."""

    GOLDEN = Path(__file__).resolve().parents[1] / "crates" / "model" / "tests" / "data" / "jpeg_scale_golden.csv"

    def test_every_golden_row_gives_its_denominator(self):
        with self.GOLDEN.open(encoding="utf-8", newline="") as f:
            rows = list(csv.DictReader(f))
        self.assertGreaterEqual(len(rows), 20)
        for r in rows:
            w, h, lo, sh, d = (int(r[k]) for k in ("width", "height", "min_long", "min_short", "denom"))
            self.assertEqual(jpeg_scale_denom(w, h, lo, sh), d, f"{w}x{h} min {lo}/{sh}")

    def test_the_analysis_minimums_are_the_draft_sides(self):
        self.assertEqual(ANALYSIS_DRAFT_SIDES, (512, 320))
        self.assertEqual(analysis_denom(1024, 768), jpeg_scale_denom(1024, 768, 512, 320))


class TopTen(unittest.TestCase):
    def test_top_k_matches_a_stable_full_sort_with_ties(self):
        rng = np.random.default_rng(3)
        sims = np.round(rng.standard_normal((25, 300)), 1)  # rounding makes many equal similarities
        expected = np.argsort(-sims, axis=1, kind="stable")[:, :10]
        np.testing.assert_array_equal(top_k(sims, 10), expected)


class SynthDefaults(unittest.TestCase):
    """synth.py, pdq.py and verify_synth.py take their count and seed from edits.SYNTH_COUNT and SYNTH_SEED."""

    def test_the_three_parsers_use_the_shared_defaults(self):
        for script in ("synth.py", "pdq.py", "verify_synth.py"):
            tree = ast.parse((Path(__file__).parent / script).read_text(encoding="utf-8"))
            defaults = {}
            for node in ast.walk(tree):
                if (
                    isinstance(node, ast.Call)
                    and isinstance(node.func, ast.Attribute)
                    and node.func.attr == "add_argument"
                    and node.args
                    and isinstance(node.args[0], ast.Constant)
                    and node.args[0].value in ("--count", "--seed")
                ):
                    defaults[node.args[0].value] = ast.unparse(next(k.value for k in node.keywords if k.arg == "default"))
            self.assertEqual(defaults["--count"], "SYNTH_COUNT", script)
            self.assertEqual(defaults["--seed"], "SYNTH_SEED", script)

    def test_the_sample_is_the_same_for_the_same_seed(self):
        ok = np.ones(1000, dtype=bool)
        ok[::7] = False
        first = synth_sample(ok, SYNTH_COUNT, SYNTH_SEED)
        self.assertEqual(first, synth_sample(ok.copy(), SYNTH_COUNT, SYNTH_SEED))
        self.assertEqual(len(first), SYNTH_COUNT)
        self.assertTrue(all(ok[i] for i in first))


class EmptyOutputs(unittest.TestCase):
    def test_an_empty_outputs_folder_stops_with_a_message(self):
        empty = Path(tempfile.mkdtemp(prefix="resize-test-", dir=_ROOT))
        with self.assertRaises(SystemExit) as cm:
            _resize_check(empty, empty, 220)
        self.assertIn(str(empty), str(cm.exception))


class Utf8Output(unittest.TestCase):
    def test_the_standard_stream_is_utf8_and_a_print_cannot_fail(self):
        import io

        real_out = sys.stdout
        try:
            sys.stdout = io.TextIOWrapper(io.BytesIO(), encoding="cp1252")
            use_utf8_output()
            self.assertEqual(sys.stdout.encoding.lower().replace("-", ""), "utf8")
            print("≥ ok")  # would raise UnicodeEncodeError on cp1252
        finally:
            sys.stdout = real_out


if __name__ == "__main__":
    unittest.main()
