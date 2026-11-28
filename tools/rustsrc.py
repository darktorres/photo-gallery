"""The one reader of Rust source text for the repository's Python tools.

Two functions, both built on one lexer pass:

- `mask(text)` blanks the comments (line, doc and nested block comments) and the contents of literals (strings, raw
  strings, byte and C strings, char literals). A lifetime or label is code. The result has the same length as `text`
  and the same newlines, so a line number in it is the line number in the file. A `//` inside `"http://x"` is text,
  and a `{` inside `'{'` is not a brace.
- `split_tests(text)` cuts the masked text into production code and test code. A test item is one carrying
  `#[cfg(test)]` or `#[cfg(all(test, ...))]`, and it ends where Rust ends it: a keyword item (fn, struct, mod, use,
  const and the like) at its `;` at zero bracket depth, or at the `}` that closes its first body; a field, variant,
  arm or statement at its `,` or `;` at zero depth, at the `}` that closes its first brace, or before the bracket
  that encloses it. The text of each item is blanked in place, so the line numbers hold. The `mod name;` files that
  test items declare are reported, and so is a file-level `#![cfg(test)]`, which makes the whole file test code.

Every tool that reads Rust takes its text from here: a private comment stripper or a cut at the first test attribute
is a second reader, and it is what this module replaces. It is a lexer and a bracket counter, not a parser. It does
not expand macros (a macro that yields test-only code is production code to it), and a `<` is counted only in a
field's type.
"""

import re
from typing import NamedTuple

# Where a comment or a literal starts: a line or block comment, a string, a char (or a lifetime, which the char rule
# then rejects), and a raw string, optionally byte or C (`r"`, `r#"`, `br"`, `cr#"`). A raw prefix must not continue an
# identifier, so `bar"` is not one.
_OPEN = re.compile(r"//|/\*|\"|'|(?<!\w)[bc]?r(#*)\"")
# A char literal: one character or one escape, then its closing quote on the same line. `'a` with no closing quote is
# a lifetime.
_CHAR = re.compile(r"'(?:\\.[^'\n]*|[^\\'\n])'")
_STRING = re.compile(r'"(?:[^"\\]|\\.)*"', re.DOTALL)
_BLOCK = re.compile(r"/\*|\*/")
_NOT_NEWLINE = re.compile(r"[^\n]")
_BRACKETS = re.compile(r"[\[\]]")
_DELIM = re.compile(r"[()\[\]{};,<>]")
_WS = re.compile(r"\s*")
_ATTR_START = re.compile(r"\s*#\[")
# A test attribute, as an outer attribute of an item (`#[cfg(test)]`, `#[cfg(all(test, feature = "x"))]`).
TEST_ATTR = re.compile(r"#\[cfg\((?:test|all\(test\b[^\]]*\))\)\]")
# A test attribute on the file itself: `#![cfg(test)]`.
TEST_FILE_ATTR = re.compile(r"#!\[cfg\((?:test|all\(test\b[^\]]*\))\)\]")
# What an item is by its first words, after its visibility and its qualifiers. Such an item ends at its `;` or body.
_ITEM = re.compile(
    r"(?:pub(?:\([^)]*\))?\s+)?(?:(?:async|unsafe|const|default|extern)\s+)*"
    r"(?:fn|struct|enum|union|mod|impl|trait|type|static|const|use|extern|macro_rules!)\b"
)
# A field of a struct: `name: Type`, and then its type's `<` and `>` count for the `,` that ends it.
_FIELD = re.compile(r"(?:pub(?:\([^)]*\))?\s+)?\w+\s*:(?!:)")
_MOD_FILE = re.compile(r"(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;")


class Split(NamedTuple):
    """A Rust file cut in two. Both parts have the file's lines (the other part's items are blanked, newlines kept)."""

    production: str  # the code outside test items
    tests: str  # the code of the test items
    test_mods: frozenset[str]  # the names of the `mod name;` files that test items declare
    test_file: bool  # a `#![cfg(test)]` file: all of it is test code


def _blank(text: str, spans: list[tuple[int, int]]) -> str:
    """`text` with each (start, end) span blanked to spaces, its newlines kept."""
    out, pos = [], 0
    for start, end in spans:
        out.append(text[pos:start])
        out.append(_NOT_NEWLINE.sub(" ", text[start:end]))
        pos = end
    out.append(text[pos:])
    return "".join(out)


def _gaps(spans: list[tuple[int, int]], size: int) -> list[tuple[int, int]]:
    """The spans between `spans` (sorted, not overlapping) and the ends of a text of `size` characters."""
    gaps, pos = [], 0
    for start, end in spans:
        gaps.append((pos, start))
        pos = end
    gaps.append((pos, size))
    return gaps


def _block_end(text: str, start: int) -> int:
    """The end of the block comment that opens at `start`. Block comments nest."""
    depth = 0
    for m in _BLOCK.finditer(text, start):
        if m.group() == "/*":
            depth += 1
        else:
            depth -= 1
            if depth == 0:
                return m.end()
    return len(text)


def mask(text: str, keep_literals: bool = False) -> str:
    """`text` with its comments blanked, and its literals too unless `keep_literals` (then only the comments go). The
    result has the same length and lines as `text`."""
    spans = []
    pos = 0
    while True:
        m = _OPEN.search(text, pos)
        if m is None:
            break
        start, opener = m.start(), m.group()
        literal = False
        if opener == "//":
            end = text.find("\n", start)
            end = len(text) if end < 0 else end
        elif opener == "/*":
            end = _block_end(text, start)
        elif opener == "'":
            char = _CHAR.match(text, start)
            if char is None:  # a lifetime or a label: code
                pos = start + 1
                continue
            end, literal = char.end(), True
        elif opener == '"':
            string = _STRING.match(text, start)
            end, literal = (string.end() if string else len(text)), True
        else:  # a raw string: no escapes, and it ends at a quote with as many hashes as it opened with
            close = '"' + "#" * opener.count("#")
            found = text.find(close, m.end())
            end, literal = (len(text) if found < 0 else found + len(close)), True
        if not literal or not keep_literals:
            spans.append((start, end))
        pos = end
    return _blank(text, spans)


def _bracket_end(code: str, open_at: int) -> int:
    """The index just past the `]` that closes the `[` at `open_at`."""
    depth = 0
    for m in _BRACKETS.finditer(code, open_at):
        depth += 1 if m.group() == "[" else -1
        if depth == 0:
            return m.end()
    return len(code)


def _after_attributes(code: str, pos: int) -> int:
    """The index of the first word after any outer attributes that start at `pos`."""
    while True:
        m = _ATTR_START.match(code, pos)
        if m is None:
            return _WS.match(code, pos).end()
        pos = _bracket_end(code, m.end() - 1)


def _item_end(code: str, start: int) -> int:
    """The end (exclusive) of the item whose text starts at `start` of the masked `code`."""
    keyword = _ITEM.match(code, start) is not None
    field = not keyword and _FIELD.match(code, start) is not None
    depth = angle = 0
    for m in _DELIM.finditer(code, start):
        ch = m.group()
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            if depth == 0:  # the bracket that encloses the item closes: the item ends before it
                return m.start()
            depth -= 1
            if ch == "}" and depth == 0:
                return m.end()
        elif depth:
            continue
        elif ch == ";" or (ch == "," and not keyword and angle == 0):
            return m.end()
        elif field and ch == "<":
            angle += 1
        elif field and ch == ">" and angle and code[m.start() - 1] not in "-=":
            angle -= 1
    return len(code)


def split_tests(text: str, keep_literals: bool = False) -> Split:
    """`text` cut into production code and test code (see the module docstring). `keep_literals` keeps the literals'
    text in both parts (the comments are blanked either way)."""
    code = mask(text)
    kept = mask(text, keep_literals=True) if keep_literals else code
    if TEST_FILE_ATTR.search(code):
        return Split(_NOT_NEWLINE.sub(" ", kept), kept, frozenset(), True)
    spans: list[tuple[int, int]] = []
    test_mods: set[str] = set()
    pos = 0
    for m in TEST_ATTR.finditer(code):
        if m.start() < pos:  # inside an item already blanked
            continue
        item = _after_attributes(code, m.end())
        end = _item_end(code, item)
        decl = _MOD_FILE.match(code, item)
        if decl:
            test_mods.add(decl.group(1))
        spans.append((m.start(), end))
        pos = end
    production = _blank(kept, spans)
    tests = _blank(kept, [(s, e) for s, e in _gaps(spans, len(kept)) if s < e])
    return Split(production, tests, frozenset(test_mods), False)
