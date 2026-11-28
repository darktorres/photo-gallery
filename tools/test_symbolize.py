"""The raw profile rule of tools/profiling/callgraph/symbolize.py (RV-0977): a raw profile (PREFIX.<pid>-<thread>.raw) is never
changed, and its named profile is written beside it, without the .raw. The symbol lookups are faked: a profile with no
address to name needs none of dbghelp, so these run on any OS that imports the module."""

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "profiling" / "callgraph"))

import symbolize

RAW = "version: 1\ncreator: callgraph test\npid: 1\npositions: instr\nevents: Ir\n\nfl=(1) main.rs\nfn=(1) main\n1 10\n2 5\n"


class FakeSymbols:
    """The lookups symbolize.py makes (`Symbols`): with no image and no address to name, every answer is the unknown one."""

    def add_image(self, low, high, path):
        pass

    def base_of(self, _path):
        return None

    def name(self, _addr):
        return None

    def line(self, _addr):
        return ("???", 0)

    def close(self):
        pass


class FakeDemangler:
    missing = False
    cxxfilt = "llvm-cxxfilt"

    def demangle(self, names):
        return {name: name for name in names}


class RawProfiles(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def test_the_named_profile_is_beside_the_raw_one_without_the_suffix(self):
        self.assertEqual(symbolize.named_path(Path("D/ready.1234-02.raw")).name, "ready.1234-02")

    def test_the_raw_profile_is_never_changed(self):
        raw = self.folder / "ready.1234-02.raw"
        raw.write_text(RAW, encoding="utf-8", newline="\n")
        before = raw.read_bytes()
        counts = symbolize.symbolize(raw, FakeSymbols(), FakeDemangler())
        self.assertIsNotNone(counts)
        self.assertEqual(raw.read_bytes(), before, "the measurement is kept as measured")
        self.assertTrue((self.folder / "ready.1234-02").is_file(), "the named profile is written beside it")

    def test_a_named_profile_is_refused_so_it_is_never_written_over(self):
        named = self.folder / "ready.1234-02"
        named.write_text(RAW, encoding="utf-8", newline="\n")
        self.assertIsNone(symbolize.symbolize(named, FakeSymbols(), FakeDemangler()))
        self.assertEqual(sorted(p.name for p in self.folder.iterdir()), ["ready.1234-02"])


if __name__ == "__main__":
    unittest.main()
