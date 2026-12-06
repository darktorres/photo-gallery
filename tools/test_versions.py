"""The version registry's conformance (crates/model/src/versions.rs): every `*VERSION` constant in the workspace is
registered there, every registered one is read by its owner, and no other file declares a version or re-exports one.

A regex scan of the Rust sources, not a parser: a version constant is a `const NAME_VERSION` line at the start of a line
(with an optional `pub` or `pub(crate)`), a re-export is a `use` item that names a `*VERSION` outside `versions::`, and an
owner reads a registry constant as `versions::NAME` in its production code: a read in a comment or in a test-only item
does not count. Run with `just test-tools`.
"""

import re
import unittest
from pathlib import Path

import boundaries
import rustsrc

REPO = Path(__file__).resolve().parent.parent
REGISTRY_FILE = REPO / "crates" / "model" / "src" / "versions.rs"

# A `*VERSION` constant declaration on one line.
CONST = re.compile(r"^\s*(?:pub(?:\(\w+\))?\s+)?const\s+(\w*VERSION\w*)\s*:")
# A `use` item (any visibility), and its body up to the `;`.
USE = re.compile(r"^\s*(?:pub(?:\(\w+\))?\s+)?use\s+([^;]+);", re.MULTILINE)
# A version's name, anywhere in a `use` body.
VERSION_NAME = re.compile(r"\b\w*VERSION\w*\b")
# A registry constant, as its owner reads it.
READ = r"versions::{name}\b"


def registry_names(text):
    """The constants `versions.rs` declares: every `pub const NAME_VERSION`-style item."""
    return [m.group(1) for line in text.splitlines() if (m := CONST.match(line))]


def version_constants(text):
    """The `*VERSION` constants declared on the lines of `text`."""
    return [m.group(1) for line in text.splitlines() if (m := CONST.match(line))]


# Crates outside the workspace whose own `*VERSION` names (a Windows SDK struct version, say) are not ours to register.
EXTERNAL_CRATES = {"windows_sys"}


def reexports(text):
    """The `use` items of `text` that import a `*VERSION` name from anywhere but the registry (`versions::`), as written.
    An external crate's constant is not a version of this workspace, so an import from one is not a re-export."""
    return [
        " ".join(m.group(1).split())
        for m in USE.finditer(text)
        if VERSION_NAME.search(m.group(1))
        and "versions::" not in m.group(1)
        and m.group(1).split("::")[0].strip() not in EXTERNAL_CRATES
    ]


def sources():
    """Every Rust source file of the workspace's crates (their `src` folders)."""
    return sorted(REPO.glob("crates/*/src/**/*.rs"))


class VersionRegistry(unittest.TestCase):
    def setUp(self):
        self.registry = registry_names(REGISTRY_FILE.read_text(encoding="utf-8"))
        self.files = {path: path.read_text(encoding="utf-8", errors="replace") for path in sources()}
        # The owners' reads are looked for in production code only, as the boundary rules read it (comments blanked, test
        # items left out).
        self.owners = {path: text for path, text in boundaries.production_files().items() if path != REGISTRY_FILE}

    def test_the_scan_finds_a_version_constant_and_skips_the_rest(self):
        self.assertEqual(version_constants("pub const IMPORT_VERSION: i64 = 3;"), ["IMPORT_VERSION"])
        self.assertEqual(version_constants("    pub(crate) const LAYOUT_VERSION: i64 = 1;"), ["LAYOUT_VERSION"])
        self.assertEqual(version_constants("const X_VERSION: i64 = 1;"), ["X_VERSION"])
        self.assertEqual(reexports("pub use params::{BORDERS_VERSION, Params};"), ["params::{BORDERS_VERSION, Params}"])
        self.assertEqual(reexports("    use pg_model::versions::{IMPORT_VERSION, THUMBS_VERSION};"), [])
        self.assertEqual(reexports("use pg_model::analysis::PLACEHOLDER_VERSION;"), ["pg_model::analysis::PLACEHOLDER_VERSION"])
        self.assertEqual(reexports("use crate::versions;"), [])
        self.assertEqual(reexports("use windows_sys::Win32::Storage::Vhd::{STORAGE_DEPENDENCY_INFO_VERSION_2};"), [])
        self.assertEqual(version_constants("pub const MAX: usize = 25;"), [])
        self.assertEqual(version_constants("let version = 2;"), [])
        self.assertEqual(version_constants('assert_eq!(x, "const A_VERSION: i64");'), [])

    def test_a_read_in_a_comment_or_a_string_is_not_a_read(self):
        masked = rustsrc.mask('// versions::IMPORT_VERSION\nlet x = "versions::CACHE_VERSION"; /* versions::PAIRING_VERSION */')
        self.assertNotIn("versions::", masked)
        self.assertEqual(masked.count("\n"), 1)

    def test_the_registry_declares_the_known_versions(self):
        self.assertTrue(self.registry, "no version constants found in crates/model/src/versions.rs")
        for name in ("IMPORT_VERSION", "PAIRING_VERSION", "CACHE_VERSION", "CATALOG_SCHEMA_VERSION"):
            self.assertIn(name, self.registry)

    def test_a_version_is_declared_and_re_exported_only_by_the_registry(self):
        # An owner names the registry's constant (`versions::NAME`, or a `use` of that path); a declaration or a re-export of
        # a version anywhere else is an alias, and every alias goes.
        declared = [
            f"{path.relative_to(REPO)}: const {name}"
            for path, text in self.files.items()
            if path != REGISTRY_FILE
            for name in version_constants(text)
        ]
        re_exported = [
            f"{path.relative_to(REPO)}: {body}"
            for path, text in self.files.items()
            if path != REGISTRY_FILE
            for body in reexports(text)
        ]
        self.assertEqual(declared + re_exported, [], "name the constant as versions::NAME; declare it only in versions.rs")

    def test_each_registry_version_is_read_by_its_owner(self):
        unread = []
        for name in self.registry:
            pattern = re.compile(READ.format(name=name))
            if not any(pattern.search(text) for text in self.owners.values()):
                unread.append(name)
        self.assertEqual(unread, [], "no owner reads these registry versions (versions::NAME)")


if __name__ == "__main__":
    unittest.main()
