"""weights.py's pins: every weight has a 64-hex SHA-256, a file name, and an https or ftp URL; the Hugging Face URLs name a
commit (not a branch), so they cannot move; the open_clip pairs and kornia's names point at specs that exist. Stdlib
unittest, no network and no torch:

    python -m unittest discover -s eval -p 'test_*.py'
"""

import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import weights  # noqa: E402

HEX64 = re.compile(r"^[0-9a-f]{64}$")
HF_COMMIT = re.compile(r"^https://huggingface\.co/[^/]+/[^/]+/resolve/([0-9a-f]{40})/[^/]+$")


class Pins(unittest.TestCase):
    def test_every_spec_has_a_sha256_a_file_and_a_fetchable_url(self):
        for name, spec in weights.SPECS.items():
            with self.subTest(name=name):
                self.assertRegex(spec.sha256, HEX64)
                self.assertTrue(spec.file)
                self.assertTrue(spec.url.startswith(("https://", "ftp://")), spec.url)

    def test_each_hugging_face_url_names_a_commit_not_a_branch(self):
        for name, spec in weights.SPECS.items():
            if "huggingface.co" in spec.url:
                with self.subTest(name=name):
                    self.assertRegex(spec.url, HF_COMMIT)

    def test_the_open_clip_pairs_and_kornia_names_point_at_pinned_specs(self):
        for pair, name in weights.OPEN_CLIP.items():
            with self.subTest(pair=pair):
                self.assertIn(name, weights.SPECS)
        for name in weights.KORNIA:
            with self.subTest(name=name):
                self.assertIn(name, weights.SPECS)

    def test_each_spec_has_its_own_cache_file(self):
        paths = [weights._dest(name) for name in weights.SPECS]
        self.assertEqual(len(set(paths)), len(paths))


if __name__ == "__main__":
    unittest.main()
