"""Tests for the saved pages in docs/research: their bytes are the ones MANIFEST.tsv pins, and the manifest and the ledger
cite the same URLs.

A capture is evidence, so its bytes must not change. Each manifest row gives the file's size and SHA-256; each capture in the
folder must have a row, and each row a file. The ledger's reference rows (those before its papers section) cite the
manifest's URLs one to one, apart from the URLs in UNSAVED, which the ledger cites with no saved copy.
"""

import hashlib
import re
import unittest
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RESEARCH = ROOT / "docs" / "research"
MANIFEST = RESEARCH / "MANIFEST.tsv"
LEDGER = RESEARCH / "REFERENCES_LEDGER.md"
PAPERS_HEADING = "## Papers kept as excerpts"
CAPTURE_SUFFIXES = {".html", ".ipynb"}
MANIFEST_HEADER = ["no", "status_or_source", "bytes", "sha256", "file", "url"]
# Cited by a ledger row, with no saved copy in docs/research (the row says so).
UNSAVED = {"https://github.com/resourcespace/resourcespace"}
LEDGER_URL = re.compile(r"^\| <(https?://[^>\s]+)>")


def norm(url):
    """A URL as the ledger writes it: `http://` is written as `https://`."""
    return "https://" + url[len("http://") :] if url.startswith("http://") else url


def manifest_rows():
    """The manifest's rows as dicts keyed by the header's names. A row with another number of fields is an error."""
    lines = MANIFEST.read_text(encoding="utf-8").splitlines()
    if not lines or lines[0].split("\t") != MANIFEST_HEADER:
        raise ValueError(f"{MANIFEST.name}: the header is not {MANIFEST_HEADER}")
    rows = []
    for number, line in enumerate(lines[1:], start=2):
        fields = line.split("\t")
        if len(fields) != len(MANIFEST_HEADER):
            raise ValueError(f"{MANIFEST.name} line {number}: {len(fields)} fields, expected {len(MANIFEST_HEADER)}")
        rows.append(dict(zip(MANIFEST_HEADER, fields, strict=True)))
    return rows


def ledger_reference_urls():
    """The URLs the ledger's reference rows cite, in file order (the papers section is not a reference row)."""
    urls = []
    for line in LEDGER.read_text(encoding="utf-8").splitlines():
        if line.startswith(PAPERS_HEADING):
            break
        match = LEDGER_URL.match(line)
        if match:
            urls.append(norm(match.group(1)))
    return urls


class ResearchManifest(unittest.TestCase):
    def setUp(self):
        self.rows = manifest_rows()

    def test_each_row_matches_its_file_in_bytes_and_sha256(self):
        for row in self.rows:
            with self.subTest(file=row["file"]):
                path = RESEARCH / row["file"]
                self.assertTrue(path.is_file(), f"{row['file']} is listed but missing")
                data = path.read_bytes()
                self.assertEqual(len(data), int(row["bytes"]), f"{row['file']}: size differs from the manifest")
                self.assertEqual(hashlib.sha256(data).hexdigest(), row["sha256"], f"{row['file']}: sha256 differs")

    def test_every_capture_in_the_folder_is_listed_and_every_row_has_a_file(self):
        listed = [row["file"] for row in self.rows]
        self.assertEqual(len(set(listed)), len(listed), "a file is listed twice in the manifest")
        on_disk = {p.name for p in RESEARCH.iterdir() if p.is_file() and p.suffix.lower() in CAPTURE_SUFFIXES}
        self.assertEqual(on_disk - set(listed), set(), "captures not listed in the manifest")
        self.assertEqual(set(listed) - on_disk, set(), "manifest rows with no file")

    def test_the_ledger_and_the_manifest_cite_the_same_urls_one_to_one(self):
        manifest_urls = [norm(row["url"]) for row in self.rows]
        self.assertEqual(len(set(manifest_urls)), len(manifest_urls), "a URL is listed twice in the manifest")
        ledger = Counter(ledger_reference_urls())
        for url, count in ledger.items():
            self.assertEqual(count, 1, f"{url} is cited by {count} ledger rows")
        cited = set(ledger)
        self.assertEqual(set(manifest_urls) - cited, set(), "manifest URLs no ledger row cites")
        self.assertEqual(cited - set(manifest_urls) - UNSAVED, set(), "ledger URLs with no manifest row")
        self.assertEqual(UNSAVED & set(manifest_urls), set(), "an UNSAVED URL has a saved copy: remove it from UNSAVED")


if __name__ == "__main__":
    unittest.main()
