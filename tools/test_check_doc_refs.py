"""check_doc_refs.py: live docs cite no line numbers and name only paths that exist. Each test builds a small repository in a
temporary folder. Stdlib unittest, no network:

    python -m unittest discover -s tools -p 'test_*.py'
"""

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import check_doc_refs


def repo(files: dict[str, str]) -> Path:
    """A repository with `files` (path -> text), in a temporary folder that lasts for the test."""
    root = Path(tempfile.mkdtemp(prefix="check-doc-refs-"))
    for rel, text in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    return root


class LiveDocs(unittest.TestCase):
    def test_the_live_set_is_the_readmes_open_items_and_the_reference_folder(self):
        root = repo(
            {
                "README.md": "",
                "crates/app/README.md": "",
                "docs/plans/OPEN_ITEMS.md": "",
                "docs/plans/REVIEW.md": "",
                "docs/reference/IO.md": "",
                "docs/research/page.md": "",
                "eval/jpeg-decoders/target/x/README.md": "",
            }
        )
        names = [p.relative_to(root).as_posix() for p in check_doc_refs.live_docs(root)]
        # Compared as sets: the order of paths depends on the platform's case rules (Windows sorts them case-insensitively).
        self.assertEqual(
            sorted(names),
            sorted(["README.md", "crates/app/README.md", "docs/plans/OPEN_ITEMS.md", "docs/reference/IO.md"]),
        )


class LineCitations(unittest.TestCase):
    def test_a_line_number_citation_is_a_violation(self):
        root = repo({"crates/a.rs": "fn x() {}\n", "docs/reference/R.md": "See crates/a.rs:12 and crates/a.rs:4-9.\n"})
        problems = check_doc_refs.check(root)
        self.assertEqual(len(problems), 2)
        self.assertIn("line-number citation crates/a.rs:12", problems[0])

    def test_a_symbol_citation_is_fine(self):
        root = repo({"crates/a.rs": "fn x() {}\n", "docs/reference/R.md": "See `x` in crates/a.rs.\n"})
        self.assertEqual(check_doc_refs.check(root), [])

    def test_a_records_citations_are_not_checked(self):
        header = "> Record: content as of commit `a655a828`, 2026-11-28.\n"
        root = repo({"crates/a.rs": "", "docs/plans/P.md": header + "Cites crates/a.rs:99 and crates/gone.rs.\n"})
        self.assertEqual(check_doc_refs.check(root), [])

    def test_a_record_without_its_header_is_a_violation(self):
        root = repo({"docs/plans/P.md": "# Plan\n\nNo header here.\n"})
        problems = check_doc_refs.check(root)
        self.assertEqual(len(problems), 1)
        self.assertIn("docs/plans/P.md: no record header", problems[0])

    def test_the_research_notes_and_the_eval_docs_are_records_too(self):
        root = repo({"docs/research/papers/X.md": "# X\n", "docs/eval/E.md": "# E\n"})
        names = sorted(p.relative_to(root).as_posix() for p in check_doc_refs.record_docs(root))
        self.assertEqual(names, ["docs/eval/E.md", "docs/research/papers/X.md"])

    def test_the_reference_docs_are_live_not_records(self):
        root = repo({"docs/reference/R.md": "# R\n", "docs/plans/OPEN_ITEMS.md": "# O\n", "README.md": "# r\n"})
        self.assertEqual(check_doc_refs.record_docs(root), [])


class Paths(unittest.TestCase):
    def test_a_missing_path_is_a_violation(self):
        root = repo({"docs/reference/R.md": "The code is in crates/gone/lib.rs.\n"})
        problems = check_doc_refs.check(root)
        self.assertEqual(len(problems), 1)
        self.assertIn("path does not exist: crates/gone/lib.rs", problems[0])

    def test_a_removed_file_written_with_its_rev_is_not_checked(self):
        root = repo({"docs/reference/R.md": "It was at 75a9354c:crates/gone/lib.rs before the move.\n"})
        self.assertEqual(check_doc_refs.check(root), [])

    def test_a_glob_or_brace_pattern_is_not_checked(self):
        root = repo({"docs/reference/R.md": "All of crates/*/src and docs/webclient/{A,B}.md are listed.\n"})
        self.assertEqual(check_doc_refs.check(root), [])

    def test_a_closed_block_is_not_checked(self):
        root = repo(
            {
                "crates/README.md": (
                    "<!-- check-doc-refs: off -->\n"
                    "| old | crates/gone/lib.rs:12 |\n"
                    "<!-- check-doc-refs: on -->\n"
                    "After the block, crates/gone/other.rs is checked.\n"
                )
            }
        )
        problems = check_doc_refs.check(root)
        self.assertEqual(len(problems), 1)
        self.assertIn("crates/gone/other.rs", problems[0])


if __name__ == "__main__":
    unittest.main()
