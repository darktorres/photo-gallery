"""common.py's test-set paths and labels: image_list on a temporary datasets tree, the labelled structure ground_truth
reads from it, and an unlabelled list. Stdlib unittest plus Pillow, no GPU:

    python -m unittest discover -s eval -p 'test_*.py'
"""

import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

from PIL import Image

_ROOT = Path(tempfile.mkdtemp(prefix="groundtruth-test-"))
os.environ["PG_ROOT"] = str(_ROOT)
os.environ["PG_DATA_ROOT"] = str(_ROOT / "datasets")
os.environ["PG_WORK_DIR"] = str(_ROOT / "eval")
os.environ["PG_CACHE_DIR"] = str(_ROOT / "cache")

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402 (after the environment above)

TEST_TREE = [
    "dups2/001/a.jpg",
    "dups2/001/b.jpg",
    "dups2/002/c.jpg",
    "dups2/002/d.jpg",
    "dups2/003/e.jpg",  # a folder of one: not a group
    "dups2/loose.jpg",  # a loose file: unpaired
    "similiar_but_not_dups/x.jpg",
]


def write_tree(root: Path, rels: list[str]) -> None:
    for rel in rels:
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        Image.new("RGB", (4, 4)).save(path, "JPEG")


class ImageListTest(unittest.TestCase):
    def setUp(self) -> None:
        shutil.rmtree(common.DATA_ROOT, ignore_errors=True)
        shutil.rmtree(common.WORK_DIR, ignore_errors=True)
        write_tree(common.DATA_ROOT / common.TEST_SET, TEST_TREE)

    def test_a_fresh_list_holds_the_test_sets_images_under_its_prefix_and_is_cached(self) -> None:
        files = common.image_list()
        self.assertEqual(files, sorted(common.TEST_PREFIX + rel for rel in TEST_TREE))
        self.assertEqual((common.WORK_DIR / "files.txt").read_text(encoding="utf-8").splitlines(), files)

    def test_a_cache_from_before_the_prefix_is_migrated_once_with_its_order_kept(self) -> None:
        common.WORK_DIR.mkdir(parents=True, exist_ok=True)
        (common.WORK_DIR / "files.txt").write_text("\n".join(["dups2/002/d.jpg", "dups2/001/a.jpg"]), encoding="utf-8")
        files = common.image_list()
        self.assertEqual(files, ["pinterest/dups2/002/d.jpg", "pinterest/dups2/001/a.jpg"])
        self.assertEqual(common.image_list(), files)  # the rewritten cache is read as it is

    def test_a_missing_test_set_stops_with_the_setting_to_change(self) -> None:
        shutil.rmtree(common.DATA_ROOT / common.TEST_SET)
        with self.assertRaises(SystemExit) as caught:
            common.image_list()
        self.assertIn("PG_DATA_ROOT", str(caught.exception))


class GroundTruthTest(unittest.TestCase):
    def test_the_labelled_structure_of_a_test_set_tree(self) -> None:
        files = [common.TEST_PREFIX + rel for rel in TEST_TREE] + ["planted/edit/z.jpg"]
        gt = common.ground_truth(files)
        self.assertEqual([g.tolist() for g in gt.groups], [[0, 1], [2, 3]])
        self.assertEqual(gt.positives.tolist(), [[0, 1], [2, 3]])
        self.assertEqual(gt.negative_pool.tolist(), [6])
        self.assertEqual(gt.unpaired_pool.tolist(), [5])

    def test_an_unlabelled_list_gives_empty_int64_arrays_of_the_right_shape(self) -> None:
        gt = common.ground_truth([common.TEST_PREFIX + "planted/edit/z.jpg", "other/b.jpg"])
        self.assertEqual(gt.groups, [])
        for arr, shape in ((gt.positives, (0, 2)), (gt.negative_pool, (0,)), (gt.unpaired_pool, (0,))):
            self.assertEqual(arr.dtype.name, "int64")
            self.assertEqual(arr.shape, shape)

    def test_rows_outside_the_test_set_prefix_are_not_labelled(self) -> None:
        gt = common.ground_truth(["dups2/001/a.jpg", "dups2/001/b.jpg"])  # DATA_ROOT-relative without the prefix
        self.assertEqual(gt.groups, [])
        self.assertEqual(gt.positives.shape, (0, 2))


if __name__ == "__main__":
    unittest.main()
