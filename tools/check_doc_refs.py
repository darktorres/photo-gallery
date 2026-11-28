#!/usr/bin/env python3
"""The live docs cite code by symbol or test name, never by line number, and the paths they name exist (RV-0386,
RV-1431, RV-1432). `just lint` runs it (tools/lint.py).

The live docs are the READMEs, docs/plans/OPEN_ITEMS.md and docs/reference/. Two rules for live docs:

- no `path:line` or `path:line-line` citation of a repository file (a symbol or a test name stays true; a line does not);
- every repository path a live doc names exists. A removed file is written `rev:path` (the rev is not a path, so it is not
  checked), and a block the doc closes with `<!-- check-doc-refs: off -->` ... `<!-- check-doc-refs: on -->` is not checked
  (the old-path table in crates/README.md).

Records (every other doc under docs/: plans, reviews, ledgers, the webclient designs, eval, perf and research notes) are
dated snapshots and are never re-cited, so their citations are not checked. Each record must say, in its first 15 lines,
which content it records:

    > Record: content as of commit `<hash>`, <YYYY-MM-DD>.
"""

import re
import sys
from pathlib import Path

LINE_CITE = re.compile(
    r"(?<![\w/.-])((?:[\w.-]+/)*[\w.-]+\.(?:rs|py|qml|md|toml|yml|yaml|sh|just|ftl|sql|json|jsonl|js|ts|cpp|h|cc|golden|tsv|txt)):\d+(?:[-,]\d+)*"
)
# A repository path: a root directory the project uses, then the rest. `rev:path` is not matched (the `:` before it).
PATH = re.compile(r"(?<![\w/.:-])((?:crates|docs|tools|eval|\.github|docker|vendor)/[\w./-]+)")
OFF = "<!-- check-doc-refs: off -->"
ON = "<!-- check-doc-refs: on -->"
SKIP_DIRS = {"target", "node_modules", ".venv", ".git", "__pycache__", "research", "jpeg-decoders"}
RECORD_HEADER = re.compile(r"^> Record: content as of commit `[0-9a-f]{7,40}`, \d{4}-\d{2}-\d{2}\.$", re.MULTILINE)
HEADER_LINES = 15


def live_docs(root: Path) -> list[Path]:
    """The live docs under `root`: every README, OPEN_ITEMS.md and the reference folder."""
    found = []
    for path in root.rglob("*.md"):
        rel = path.relative_to(root)
        if any(part in SKIP_DIRS for part in rel.parts):
            continue
        if path.name == "README.md" or rel.as_posix() == "docs/plans/OPEN_ITEMS.md" or rel.parts[:2] == ("docs", "reference"):
            found.append(path)
    return sorted(found)


def check_file(path: Path, root: Path) -> list[str]:
    """Violations in one live doc, as `file:line: message` lines."""
    rel = path.relative_to(root).as_posix()
    problems = []
    off = False
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        stripped = line.strip()
        if stripped == OFF:
            off = True
            continue
        if stripped == ON:
            off = False
            continue
        if off:
            continue
        problems.extend(
            f"{rel}:{number}: line-number citation {match.group(0)}; cite the symbol or the test instead"
            for match in LINE_CITE.finditer(line)
        )
        for match in PATH.finditer(line):
            token = match.group(1).rstrip("./,);")
            # A glob or a brace pattern (`crates/*/src`, `docs/{A,B}.md`) names several paths: not one to check.
            if line[match.end(1) : match.end(1) + 1] in ("*", "{") or "*" in token or "{" in token:
                continue
            if not (root / token).exists():
                problems.append(f"{rel}:{number}: path does not exist: {token}")
    return problems


def record_docs(root: Path) -> list[Path]:
    """The records under docs/: every doc there that is not live (reference, OPEN_ITEMS.md, a README). The research notes
    count (their captured pages are HTML and are not Markdown, so they are not among them)."""
    found = []
    for path in root.glob("docs/**/*.md"):
        rel = path.relative_to(root)
        if rel.parts[:2] == ("docs", "reference") or rel.as_posix() == "docs/plans/OPEN_ITEMS.md" or path.name == "README.md":
            continue
        if any(part in {"target", "node_modules", ".venv", "__pycache__"} for part in rel.parts):
            continue
        found.append(path)
    return sorted(found)


def check_record(path: Path, root: Path) -> list[str]:
    """A record without its header in the first lines is a violation."""
    head = "\n".join(path.read_text(encoding="utf-8").splitlines()[:HEADER_LINES])
    if RECORD_HEADER.search(head):
        return []
    rel = path.relative_to(root).as_posix()
    return [f"{rel}: no record header in its first {HEADER_LINES} lines (> Record: content as of commit `<hash>`, <date>.)"]


def check(root: Path) -> list[str]:
    problems = []
    for path in live_docs(root):
        problems.extend(check_file(path, root))
    for path in record_docs(root):
        problems.extend(check_record(path, root))
    return problems


def main() -> int:
    root = Path(__file__).resolve().parents[1]
    problems = check(root)
    for problem in problems:
        print(problem)
    if problems:
        print(f"check_doc_refs: {len(problems)} problem(s) in the live docs")
        return 1
    print("check_doc_refs: the live docs cite no line numbers, and every path they name exists")
    return 0


if __name__ == "__main__":
    sys.exit(main())
