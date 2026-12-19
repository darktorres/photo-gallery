"""Tests of pgtools.py (stdlib unittest: `just test-tools`): the `.env` reading, the helpers the tools share, and the rule that
every error exit of a tool is pgtools.fail."""

import ast
import contextlib
import io
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import ClassVar
from unittest import mock

import pgtools
from pgtools import env_pairs, env_value, load_env_file

TOOLS = Path(__file__).resolve().parent


def pairs_of(text: str):
    """The (key, value) pairs of a `.env` file with this text, read as load_env_file reads it."""
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / ".env"
        path.write_text(text, encoding="utf-8")
        return env_pairs(path)


class EnvValue(unittest.TestCase):
    def test_a_bare_value_is_kept(self):
        self.assertEqual(env_value("D:/PhotoGallery"), "D:/PhotoGallery")

    def test_a_quoted_value_loses_its_quotes(self):
        self.assertEqual(env_value('"C:/Program Files/LLVM"'), "C:/Program Files/LLVM")
        self.assertEqual(env_value("'a $HOME \\ b'"), "a $HOME \\ b", "single quotes take $ and backslash literally")
        self.assertEqual(env_value('"it\'s"'), "it's")

    def test_an_empty_value_is_unset(self):
        self.assertIsNone(env_value(""))
        self.assertIsNone(env_value('""'))
        self.assertIsNone(env_value("''"))

    def test_what_just_would_read_differently_is_refused(self):
        for value in ["a b", "a#b", '"open', "'open", '"a"b"', '"a$b"', '"a\\b"', "a$b", "a\\b", "'a'b'", 'a"b']:
            with self.subTest(value=value), self.assertRaises(ValueError):
                env_value(value)


class EnvPairs(unittest.TestCase):
    def test_comments_blank_lines_and_the_shapes_of_a_value(self):
        self.assertEqual(
            pairs_of("# a comment\n\nA=bare\nB=\"quoted value\"\nC='single $x'\nD=\n"),
            [("A", "bare"), ("B", "quoted value"), ("C", "single $x"), ("D", None)],
        )

    def test_a_refused_line_names_the_file_and_the_line(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            pairs_of("A=1\nexport B=2\n")
        self.assertIn(".env line 2", err.getvalue())

    def test_a_line_without_a_key_is_refused(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            pairs_of("A B=1\n")


@unittest.skipUnless(shutil.which("just"), "just is not installed: the conformance run needs it")
class JustReadsTheSame(unittest.TestCase):
    """Every value this loader accepts is the value `just` reads from the same `.env` (its dotenv-load)."""

    CASES: ClassVar[dict[str, str]] = {
        "PG_TEST_BARE": "D:/PhotoGallery",
        "PG_TEST_SPACED": '"C:/Program Files/LLVM/bin"',
        "PG_TEST_SINGLE": "'a $HOME \\ b'",
        "PG_TEST_APOS": '"it\'s"',
    }

    def test_just_reads_each_case_as_this_loader_does(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / ".env").write_text("".join(f"{k}={v}\n" for k, v in self.CASES.items()), encoding="utf-8")
            (root / "justfile").write_text(
                "set dotenv-load\n\n" + "".join(f'{name} := env_var_or_default("{name}", "UNSET")\n' for name in self.CASES),
                encoding="utf-8",
            )
            ours = dict(env_pairs(root / ".env"))
            for name in self.CASES:
                with self.subTest(name=name):
                    result = subprocess.run(
                        ["just", "--justfile", str(root / "justfile"), "--evaluate", name],
                        cwd=root,
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout.rstrip("\r\n"), ours[name])


class LoadEnvFile(unittest.TestCase):
    """The repository's `.env` is read into the environment, except in the container (PG_CONTAINER, docker/Dockerfile)."""

    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        (Path(self.folder.name) / ".env").write_text("TEST_PG_KEY=from-file\n", encoding="utf-8")
        self.environ = mock.patch.dict(os.environ)
        self.environ.start()
        self.addCleanup(self.environ.stop)
        self.addCleanup(self.folder.cleanup)
        os.environ.pop("TEST_PG_KEY", None)
        os.environ.pop("PG_CONTAINER", None)
        self.repo = mock.patch.object(pgtools, "REPO", Path(self.folder.name))
        self.repo.start()
        self.addCleanup(self.repo.stop)

    def test_a_host_reads_the_file(self):
        load_env_file()
        self.assertEqual(os.environ.get("TEST_PG_KEY"), "from-file")

    def test_a_variable_already_set_keeps_its_value(self):
        os.environ["TEST_PG_KEY"] = "from-shell"
        load_env_file()
        self.assertEqual(os.environ.get("TEST_PG_KEY"), "from-shell")

    def test_a_container_reads_no_file(self):
        os.environ["PG_CONTAINER"] = "1"
        load_env_file()
        self.assertNotIn("TEST_PG_KEY", os.environ)


class FunctionBody(unittest.TestCase):
    SOURCE = "fn before() {\n    1\n}\n\npub fn process(name: &str) -> u8 {\n    let x = 2;\n    x\n}\n\nfn after() {}\n"

    def test_the_body_runs_from_the_header_to_the_closing_brace(self):
        self.assertEqual(
            pgtools.function_body(self.SOURCE, "pub fn process("),
            "pub fn process(name: &str) -> u8 {\n    let x = 2;\n    x",
        )

    def test_a_drifted_header_raises(self):
        with self.assertRaises(ValueError):
            pgtools.function_body(self.SOURCE, "pub(crate) fn process(")

    def test_a_body_without_a_closing_brace_raises(self):
        with self.assertRaises(ValueError):
            pgtools.function_body("pub fn process() {\n    1\n", "pub fn process(")


class CatalogNameKey(unittest.TestCase):
    """The tools' `path_name_key` is the catalog's: the cases `pg_model::name`'s pinned test pins
    (`the_upcase_key_of_text_is_pinned`), read from the same generated table."""

    def test_windows_keys_are_the_pinned_ones(self):
        key = pgtools.catalog_name_key("windows")
        text = lambda s: key(s.encode("utf-8"))  # noqa: E731
        # Alpha, sigma and the dotless i by their code points: they look like Latin letters.
        alpha_sigma, dotless_i = chr(0x03B1) + chr(0x03C3), chr(0x0131)
        self.assertEqual(text("Plain.jpg"), b"PLAIN.JPG")
        self.assertEqual(text("Σίσυφος"), "ΣΊΣΥΦΟς".encode())
        self.assertEqual(text(alpha_sigma), text("ΑΣ"))
        self.assertNotEqual(text("ας"), text("ΑΣ"))
        self.assertEqual(text("İstanbul"), "İSTANBUL".encode())
        self.assertEqual(text(dotless_i + "i"), (dotless_i + "I").encode())
        self.assertEqual(text("ſµ"), "ſµ".encode())
        georgian_an = chr(0x10D0)
        self.assertEqual(text(georgian_an), georgian_an.encode(), "Georgian an: its Mtavruli capital is Unicode 11's")
        self.assertEqual(text("straße"), "STRAßE".encode())
        self.assertEqual(text("\U00010428"), "\U00010428".encode(), "supplementary: kept")
        self.assertEqual(text("a\x01b\x02c"), b"A\x01B\x02C")
        self.assertEqual(text("😀 x"), "😀 X".encode())
        self.assertEqual(key(b"a\xed\xa0\x80"), b"A\xed\xa0\x80", "an encoded lone surrogate is kept")
        self.assertEqual(key(b"a\xff"), b"A\xff", "a stray byte is kept")
        self.assertIsNone(key(None))

    def test_posix_keys_are_the_exact_bytes(self):
        key = pgtools.catalog_name_key("posix")
        self.assertEqual(key(b"Plain.jpg"), b"Plain.jpg")
        self.assertEqual(key("ας"), "ας".encode())


class FailIsTheOnlyStringExit(unittest.TestCase):
    """Every error exit of a tool is pgtools.fail, which names the running script: a string `sys.exit` or `SystemExit` anywhere
    else would print its own message (or none). `sys.exit(__doc__)` and an exit code are not string exits."""

    @staticmethod
    def is_text(node) -> bool:
        if isinstance(node, ast.Constant):
            return isinstance(node.value, str)
        if isinstance(node, ast.JoinedStr):
            return True
        return (
            isinstance(node, ast.BinOp)
            and isinstance(node.op, ast.Add)
            and (FailIsTheOnlyStringExit.is_text(node.left) or FailIsTheOnlyStringExit.is_text(node.right))
        )

    @staticmethod
    def is_exit(call: ast.Call) -> bool:
        func = call.func
        if isinstance(func, ast.Attribute) and func.attr == "exit" and isinstance(func.value, ast.Name):
            return func.value.id == "sys"
        return isinstance(func, ast.Name) and func.id == "SystemExit"

    def test_no_tool_exits_with_a_string_except_through_pgtools_fail(self):
        found = []
        for path in sorted(TOOLS.rglob("*.py")):
            if path.name == "pgtools.py" or "node_modules" in path.parts or "__pycache__" in path.parts:
                continue
            tree = ast.parse(path.read_text(encoding="utf-8"), str(path))
            found += [
                f"{path.relative_to(TOOLS).as_posix()}:{node.lineno}"
                for node in ast.walk(tree)
                if isinstance(node, ast.Call) and self.is_exit(node) and node.args and self.is_text(node.args[0])
            ]
        self.assertEqual(found, [], "end these with pgtools.fail(message) instead")


class Fail(unittest.TestCase):
    def test_the_message_is_prefixed_with_the_running_script(self):
        err = io.StringIO()
        with (
            mock.patch.object(sys, "argv", ["/x/build_static_qt.py"]),
            contextlib.redirect_stderr(err),
            self.assertRaises(SystemExit) as caught,
        ):
            pgtools.fail("the download failed")
        self.assertEqual(err.getvalue(), "build_static_qt.py: the download failed\n")
        self.assertEqual(caught.exception.code, 1)


class StaticDir(unittest.TestCase):
    def setUp(self):
        self.environ = mock.patch.dict(os.environ)
        self.environ.start()
        self.addCleanup(self.environ.stop)

    def test_the_default_is_under_pg_root(self):
        os.environ["PG_ROOT"] = str(Path("D:/tools"))
        self.assertEqual(pgtools.static_dir("ffmpeg", "--work"), Path("D:/tools") / "static" / "ffmpeg")

    def test_unset_names_the_option_that_overrides_it(self):
        os.environ.pop("PG_ROOT", None)
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            pgtools.static_dir("qt", "--work, --jpeg and --ffmpeg")
        self.assertIn("PG_ROOT is not set: pass --work, --jpeg and --ffmpeg, or set it in .env", err.getvalue())


class WindowsFolders(unittest.TestCase):
    def setUp(self):
        self.environ = mock.patch.dict(os.environ)
        self.environ.start()
        self.addCleanup(self.environ.stop)

    def test_a_set_variable_is_its_folder(self):
        os.environ["PROGRAMFILES"] = str(Path("C:/PF"))
        self.assertEqual(pgtools.windows_folder("PROGRAMFILES"), Path("C:/PF"))
        self.assertEqual(pgtools.windows_folder_or_none("PROGRAMFILES"), Path("C:/PF"))

    def test_an_unset_variable_ends_the_program_naming_it(self):
        os.environ.pop("PROGRAMFILES", None)
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            pgtools.windows_folder("PROGRAMFILES")
        self.assertIn("PROGRAMFILES is not set", err.getvalue())
        self.assertIsNone(pgtools.windows_folder_or_none("PROGRAMFILES"))


class StaticBuildEnvironment(unittest.TestCase):
    def test_the_msvc_folder_comes_first_then_msys_then_the_rest(self):
        # The rest of PATH is any two entries: a drive-letter entry would split on the colon of os.pathsep off Windows.
        rest = os.pathsep.join(["rest-a", "rest-b"])
        with tempfile.TemporaryDirectory() as folder, mock.patch.dict(os.environ, {"PATH": rest}, clear=False):
            msys = Path(folder)
            (msys / "usr" / "bin").mkdir(parents=True)
            cl = str(Path(folder) / "msvc" / "cl.exe")
            with mock.patch.object(pgtools, "import_msvc_environment", return_value=cl) as imported:
                self.assertEqual(pgtools.static_build_environment(Path("BT"), msys), cl)
            imported.assert_called_once_with(Path("BT"), pgtools.MSVC_TOOLSET)
            parts = os.environ["PATH"].split(os.pathsep)
            self.assertEqual(parts[:2], [str(Path(cl).parent), str(msys / "usr" / "bin")])
            self.assertEqual(parts[-2:], ["rest-a", "rest-b"])
            self.assertEqual(os.environ["MSYS2_PATH_TYPE"], "inherit")

    def test_a_missing_msys_ends_the_program(self):
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(pgtools, "import_msvc_environment") as imported:
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                pgtools.static_build_environment(Path("BT"), Path(folder))
            imported.assert_not_called()


class QtKitResolver(unittest.TestCase):
    NAME = "qmake.exe" if pgtools.WINDOWS else "qmake"

    def kit(self, *files):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        for name in files:
            (Path(folder.name) / name).parent.mkdir(parents=True, exist_ok=True)
            (Path(folder.name) / name).write_text("", encoding="utf-8")
        return Path(folder.name)

    def test_a_tool_is_read_from_bin_then_libexec(self):
        root = self.kit(f"libexec/qmlcachegen{'.exe' if pgtools.WINDOWS else ''}")
        self.assertEqual(pgtools.QtKit(root).tool("qmlcachegen").parent, root / "libexec")
        both = self.kit(f"bin/qmllint{'.exe' if pgtools.WINDOWS else ''}", f"libexec/qmllint{'.exe' if pgtools.WINDOWS else ''}")
        self.assertEqual(pgtools.QtKit(both).tool("qmllint").parent, both / "bin")

    def test_a_missing_tool_ends_the_program(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            pgtools.QtKit(self.kit()).tool("qmlformat")

    def test_problems_name_the_pinned_kit_and_the_fix(self):
        self.assertIn("PG_QT_DIR is not set", pgtools.qt_problem("", "9.8.7"))
        self.assertIn("no qmake", pgtools.qt_problem(str(self.kit()), "9.8.7"))
        root = self.kit(f"bin/{self.NAME}")
        with mock.patch.object(pgtools.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "9.8.6\n", "")):
            problem = pgtools.qt_problem(str(root), "9.8.7")
        self.assertIn("reports Qt 9.8.6, the Justfile pins Qt 9.8.7", problem)

    def test_the_pinned_kit_has_no_problem(self):
        root = self.kit(f"bin/{self.NAME}")
        with mock.patch.object(pgtools.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "9.8.7\n", "")):
            self.assertIsNone(pgtools.qt_problem(str(root), "9.8.7"))


class PkgModversion(unittest.TestCase):
    def test_the_version_is_returned(self):
        with mock.patch.object(pgtools.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "61.19.100\n", "")):
            self.assertEqual(pgtools.pkg_modversion("libavcodec"), "61.19.100")

    def test_a_failure_ends_the_program_naming_the_package(self):
        failed = subprocess.CompletedProcess([], 1, "", "Package libavcodec was not found")
        err = io.StringIO()
        with (
            mock.patch.object(pgtools.subprocess, "run", return_value=failed),
            contextlib.redirect_stderr(err),
            self.assertRaises(SystemExit),
        ):
            pgtools.pkg_modversion("libavcodec")
        self.assertIn("libavcodec", err.getvalue())

    def test_no_pkg_config_ends_the_program(self):
        err = io.StringIO()
        with (
            mock.patch.object(pgtools.subprocess, "run", side_effect=FileNotFoundError),
            contextlib.redirect_stderr(err),
            self.assertRaises(SystemExit),
        ):
            pgtools.pkg_modversion("libavcodec")
        self.assertIn("pkg-config is not installed", err.getvalue())


class DockerProblem(unittest.TestCase):
    def test_not_on_path(self):
        with mock.patch.object(pgtools.shutil, "which", return_value=None):
            self.assertEqual(pgtools.docker_problem(), "not on PATH: install Docker Desktop")

    def test_not_running(self):
        down = subprocess.CompletedProcess([], 1)
        with (
            mock.patch.object(pgtools.shutil, "which", return_value="docker"),
            mock.patch.object(pgtools.subprocess, "run", return_value=down),
        ):
            self.assertEqual(pgtools.docker_problem(), "not running: start Docker Desktop")

    def test_running(self):
        up = subprocess.CompletedProcess([], 0)
        with (
            mock.patch.object(pgtools.shutil, "which", return_value="docker"),
            mock.patch.object(pgtools.subprocess, "run", return_value=up),
        ):
            self.assertIsNone(pgtools.docker_problem())


class RemoveTree(unittest.TestCase):
    def test_an_absent_folder_is_nothing(self):
        with tempfile.TemporaryDirectory() as folder:
            pgtools.remove_tree(Path(folder) / "absent")

    def test_read_only_files_are_removed(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "tree"
            (root / "objects").mkdir(parents=True)
            file = root / "objects" / "pack"
            file.write_text("x", encoding="utf-8")
            file.chmod(stat.S_IREAD)
            pgtools.remove_tree(root)
            self.assertFalse(root.exists())

    def test_a_failed_removal_raises(self):
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(pgtools.shutil, "rmtree", side_effect=OSError("locked")):
            err = io.StringIO()
            with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
                pgtools.remove_tree(Path(folder))
        self.assertIn("could not remove", err.getvalue())


class NoPinsInTests(unittest.TestCase):
    """A test checks a rule, not a pin: no Justfile pin and no FFmpeg commit is written in a test, so a bump does not break a test
    that has nothing to do with it. A test that needs the real pin reads it (just_value), as test_ci_files.py does."""

    def test_no_test_writes_a_pin_as_a_literal(self):
        justfile = (pgtools.REPO / "Justfile").read_text(encoding="utf-8")
        pins = {value: name for name, value in re.findall(r'^([a-z_0-9]+) := "([^"]+)"', justfile, re.MULTILINE)}
        build = (TOOLS / "build_static_ffmpeg.py").read_text(encoding="utf-8")
        commit = re.search(r'^FFMPEG_COMMIT = "([0-9a-f]{40})"', build, re.MULTILINE)
        if commit is not None:
            pins[commit.group(1)] = "FFMPEG_COMMIT"
        found = []
        for path in sorted(TOOLS.glob("test_*.py")):
            text = path.read_text(encoding="utf-8")
            found += [f"{path.name}: {name}" for value, name in pins.items() if f'"{value}"' in text]
        self.assertEqual(found, [], "use a synthetic value in these tests, or read the pin with just_value")


class AtomicWrite(unittest.TestCase):
    def test_a_write_replaces_the_file_whole(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "perf.json"
            path.write_text("old\n", encoding="utf-8")
            pgtools.write_text_atomic(path, "new\n")
            self.assertEqual(path.read_text(encoding="utf-8"), "new\n")
            self.assertEqual(sorted(p.name for p in Path(folder).iterdir()), ["perf.json"])

    def test_a_failed_write_keeps_the_old_file_and_leaves_no_temporary(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "perf.json"
            path.write_text("old\n", encoding="utf-8")
            with self.assertRaises(RuntimeError), pgtools.atomic_path(path) as temporary:
                temporary.write_text("partial", encoding="utf-8")
                raise RuntimeError("the write broke")
            self.assertEqual(path.read_text(encoding="utf-8"), "old\n")
            self.assertEqual(sorted(p.name for p in Path(folder).iterdir()), ["perf.json"])


if __name__ == "__main__":
    unittest.main()
