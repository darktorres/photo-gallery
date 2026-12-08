"""Tests of the CI helpers (tools/ci): the GITHUB_ENV and GITHUB_PATH lines, the eval pins, and the pins: the Justfile is the
one place a version is written, so CI's workflow holds no pinned literal and every consumer agrees with the Justfile."""

import ast
import hashlib
import os
import re
import shutil
import sys
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from typing import ClassVar
from unittest import mock

from ci.github_files import env_line, path_line, pin_values
from install_exiftool import install
from pgtools import REPO, ffmpeg_link, function_body, just_value
from rustsrc import mask

WORKFLOW = (REPO / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
PINNED = {
    "qt_version": just_value("qt_version"),
    "just_version": just_value("just_version"),
    "cargo_deny_version": just_value("cargo_deny_version"),
    "cargo_machete_version": just_value("cargo_machete_version"),
    "cargo_modules_version": just_value("cargo_modules_version"),
    "uv_version": just_value("uv_version"),
    "aqtinstall_commit": just_value("aqtinstall_commit"),
    "exiftool_version": just_value("exiftool_version"),
    "exiftool_source_sha256": just_value("exiftool_source_sha256"),
    "exiftool_windows_sha256": just_value("exiftool_windows_sha256"),
    "ffmpeg_sha256": just_value("ffmpeg_sha256"),
    "rustup_init_sha256": just_value("rustup_init_sha256"),
}


class EnvLine(unittest.TestCase):
    def test_writes_name_and_value(self):
        self.assertEqual(env_line("PG_DESKTOP_CONTENT_KEY", "abc123"), "PG_DESKTOP_CONTENT_KEY=abc123\n")

    def test_refuses_a_line_break_in_the_value(self):
        with self.assertRaises(SystemExit):
            env_line("X", "a\nY=b")

    def test_refuses_a_name_that_is_not_one(self):
        with self.assertRaises(SystemExit):
            env_line("X=Y", "v")


class PathLine(unittest.TestCase):
    def test_a_relative_directory_is_taken_from_the_workspace(self):
        self.assertEqual(path_line(".deps/ffmpeg/bin", Path("/work/repo")), str(Path("/work/repo/.deps/ffmpeg/bin")) + "\n")

    def test_an_absolute_directory_is_kept(self):
        absolute = str(Path("/opt/tools").resolve())
        self.assertEqual(path_line(absolute, Path("/work/repo")), absolute + "\n")


def project_groups() -> dict:
    return tomllib.loads((REPO / "pyproject.toml").read_text(encoding="utf-8"))


def group_names(group: str, groups: dict) -> set[str]:
    """The groups a group takes by `include-group` (recursively), itself included."""
    names = {group}
    for entry in groups[group]:
        if not isinstance(entry, str):
            names |= group_names(entry["include-group"], groups)
    return names


class PinnedOnce(unittest.TestCase):
    """Each package is written in one place in pyproject.toml's dependency groups, so a bump is one edit. The one
    exception is a package in two groups that uv declares as conflicting (`[tool.uv] conflicts`): each environment writes
    its own pin, and the two are separate environments by declaration (torch: eval and quant)."""

    def test_a_package_written_twice_is_written_in_conflicting_groups_only(self):
        project = project_groups()
        conflicts = {frozenset(item["group"] for item in pair) for pair in project["tool"]["uv"]["conflicts"]}
        groups = project["dependency-groups"]
        where: dict[str, list[str]] = {}
        for name, entries in groups.items():
            for entry in entries:
                if isinstance(entry, str):
                    package = re.split(r"[=<>!~\[ ;@]", entry, maxsplit=1)[0].strip().lower().replace("_", "-")
                    where.setdefault(package, []).append(name)
        for package, names in where.items():
            for i, first in enumerate(names):
                for second in names[i + 1 :]:
                    self.assertIn(
                        frozenset({first, second}),
                        conflicts,
                        f"{package} is written in {first} and {second}, which uv does not declare as conflicting",
                    )

    def test_the_eval_and_tools_groups_take_the_image_pins_by_name(self):
        groups = project_groups()["dependency-groups"]
        for group in ("eval", "tools"):
            self.assertIn("images", group_names(group, groups), group)
        image_pins = [entry for entry in groups["images"] if isinstance(entry, str)]
        self.assertEqual(
            sorted(re.split(r"[=<>!~ ]", entry, maxsplit=1)[0].lower() for entry in image_pins),
            ["numpy", "pdqhash", "pillow", "pyvips", "pyvips-binary", "scipy"],
        )


class JustValue(unittest.TestCase):
    def justfile(self, text):
        """Patches the repository folder to one holding a Justfile with TEXT."""
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        Path(folder.name, "Justfile").write_text(text, encoding="utf-8")
        patch = mock.patch("pgtools.REPO", Path(folder.name))
        patch.start()
        self.addCleanup(patch.stop)

    def test_reads_the_literal_line(self):
        self.justfile('qt_version := "6.12.0"  # the kit\n')
        self.assertEqual(just_value("qt_version"), "6.12.0")

    def test_a_longer_name_is_not_the_one(self):
        self.justfile('qt_version_extra := "1"\nqt_version := "6.12.0"\n')
        self.assertEqual(just_value("qt_version"), "6.12.0")

    def test_another_right_hand_side_is_refused(self):
        self.justfile('qt := env("QT")\n')
        with self.assertRaises(SystemExit):
            just_value("qt")

    def test_a_second_assignment_is_refused(self):
        self.justfile('qt := "6.12.0"\nqt := "6.13.0"\n')
        with self.assertRaises(SystemExit):
            just_value("qt")


class Pins(unittest.TestCase):
    def test_the_justfile_pins_are_what_their_names_say(self):
        self.assertRegex(PINNED["qt_version"], r"^\d+\.\d+\.\d+$")
        self.assertRegex(PINNED["aqtinstall_commit"], r"^[0-9a-f]{40}$")
        # ExifTool reports two parts (13.64); both archives are of that release.
        version = PINNED["exiftool_version"]
        self.assertRegex(version, r"^\d+\.\d+$")
        self.assertRegex(PINNED["exiftool_source_sha256"], r"^[0-9a-f]{64}$")
        self.assertRegex(PINNED["exiftool_windows_sha256"], r"^[0-9a-f]{64}$")
        self.assertIn(f"/Image-ExifTool-{version}.tar.gz/", just_value("exiftool_source_url"))
        self.assertIn(f"/exiftool-{version}_64.zip/", just_value("exiftool_windows_url"))

    def test_the_windows_kit_is_under_the_drive_root(self):
        with mock.patch.object(sys, "platform", "win32"):
            values = dict(pin_values())
        self.assertEqual(values["PG_QT_DIR"], f"C:\\Qt\\{PINNED['qt_version']}\\msvc2022_64")
        self.assertEqual(values["QT_INSTALL_ROOT"], "C:\\")
        self.assertNotIn("QMAKE", values)
        # The Windows package, not the source archive: its bundled perl is what runs the tests there.
        self.assertEqual(values["EXIFTOOL_URL"], just_value("exiftool_windows_url"))
        self.assertEqual(values["EXIFTOOL_SHA256"], PINNED["exiftool_windows_sha256"])
        self.assertEqual(values["EXIFTOOL_VERSION"], PINNED["exiftool_version"])

    def test_the_ffmpeg_checksum_is_exported_as_the_cache_key(self):
        # The FFmpeg cache's key is this value (ci.yml), so a new pin is a new cache.
        self.assertRegex(PINNED["ffmpeg_sha256"], r"^[0-9a-f]{64}$")
        # The Linux pins name the runner's temp folder, which only a GitHub Actions run sets: the test sets it itself.
        with mock.patch.dict(os.environ, {"RUNNER_TEMP": "/runner-temp"}):
            self.assertEqual(dict(pin_values())["FFMPEG_SHA256"], PINNED["ffmpeg_sha256"])

    def test_the_container_checks_rustup_init_against_the_justfile_pin(self):
        # The container's rustup step verifies the installer with the same SHA-256 the Justfile pins (and ci_setup.py reads).
        self.assertRegex(PINNED["rustup_init_sha256"], r"^[0-9a-f]{64}$")
        dockerfile = (REPO / "docker" / "Dockerfile").read_text(encoding="utf-8")
        self.assertIn(f"RUSTUP_INIT_SHA256={PINNED['rustup_init_sha256']}", dockerfile)
        self.assertIn("sha256sum -c", dockerfile)

    def test_the_linux_kit_is_under_the_runner_temp_folder(self):
        qt = PINNED["qt_version"]
        runner = "/work/_runner"
        with mock.patch.object(sys, "platform", "linux"), mock.patch.dict(os.environ, {"RUNNER_TEMP": runner}):
            values = dict(pin_values())
        kit = f"{runner}/Qt/{qt}/gcc_64"
        self.assertEqual(values["PG_QT_DIR"], kit)
        self.assertEqual(values["QMAKE"], f"{kit}/bin/qmake")
        self.assertEqual(values["LD_LIBRARY_PATH"], f"{kit}/lib")
        self.assertEqual(values["EXIFTOOL_SHA256"], PINNED["exiftool_source_sha256"])
        self.assertEqual(values["EXIFTOOL_VERSION"], PINNED["exiftool_version"])
        self.assertEqual(values["EXIFTOOL_URL"], just_value("exiftool_source_url"))
        self.assertEqual(
            values["TAIKI_TOOLS"],
            f"just@{PINNED['just_version']},cargo-deny@{PINNED['cargo_deny_version']},"
            f"cargo-machete@{PINNED['cargo_machete_version']},cargo-modules@{PINNED['cargo_modules_version']},"
            f"uv@{PINNED['uv_version']}",
        )


@unittest.skipIf(sys.platform == "win32", "the fake ExifTool is a shell script")
class InstallExifTool(unittest.TestCase):
    """The install script on a local archive (no network): the checksum is refused before unpacking, and the version the
    program reports is checked."""

    def archive(self, version: str) -> tuple[str, str]:
        """A release-shaped archive (Image-ExifTool-<version>/exiftool and lib/) and its URL and SHA-256."""
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        source = Path(folder.name, f"Image-ExifTool-{version}")
        (source / "lib" / "Image").mkdir(parents=True)
        (source / "lib" / "Image" / "ExifTool.pm").write_text("1;\n", encoding="utf-8")
        program = source / "exiftool"
        program.write_text(f"#!/bin/sh\necho {version}\n", encoding="utf-8")
        program.chmod(0o755)
        archive = Path(folder.name, "release.tar.gz")
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(source, arcname=source.name)
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        return archive.as_uri(), digest

    def test_installs_the_program_and_its_lib_when_the_checksum_and_version_match(self):
        url, digest = self.archive("13.59")
        prefix = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, prefix, True)
        install(url, digest, "13.59", prefix)
        self.assertTrue((prefix / "lib" / "Image" / "ExifTool.pm").is_file())
        self.assertTrue(os.access(prefix / "exiftool", os.X_OK))

    def test_a_checksum_that_does_not_match_is_refused_before_anything_is_installed(self):
        url, _ = self.archive("13.59")
        prefix = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, prefix, True)
        with self.assertRaises(SystemExit):
            install(url, "0" * 64, "13.59", prefix)
        self.assertFalse((prefix / "exiftool").exists())

    def test_a_program_of_another_version_is_refused(self):
        url, digest = self.archive("13.58")
        prefix = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, prefix, True)
        with self.assertRaises(SystemExit):
            install(url, digest, "13.59", prefix)

    def windows_package(self, version: str) -> tuple[str, str]:
        """A Windows-package-shaped zip (exiftool-<version>_64/exiftool(-k).exe and exiftool_files/), its URL and SHA-256.
        The program is a shell script, so the zip is installed and run here as on Windows."""
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        archive = Path(folder.name, "package.zip")
        top = f"exiftool-{version}_64"
        with zipfile.ZipFile(archive, "w") as package:
            package.writestr(f"{top}/exiftool(-k).exe", f"#!/bin/sh\necho {version}\n")
            package.writestr(f"{top}/exiftool_files/lib/Image/ExifTool.pm", "1;\n")
            package.writestr(f"{top}/README.txt", "\n")
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        return archive.as_uri(), digest

    def test_installs_the_windows_package_as_exiftool_exe_beside_its_files(self):
        url, digest = self.windows_package("9.99")
        prefix = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, prefix, True)
        install(url, digest, "9.99", prefix)
        self.assertTrue(os.access(prefix / "exiftool.exe", os.X_OK))
        self.assertTrue((prefix / "exiftool_files" / "lib" / "Image" / "ExifTool.pm").is_file())
        self.assertFalse((prefix / "exiftool(-k).exe").exists())

    def test_an_archive_of_another_kind_is_refused(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        archive = Path(folder.name, "page.html")
        archive.write_text("<html>a download page, not the archive</html>", encoding="utf-8")
        prefix = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, prefix, True)
        with self.assertRaises(SystemExit):
            install(archive.as_uri(), hashlib.sha256(archive.read_bytes()).hexdigest(), "9.99", prefix)


class WorkflowPins(unittest.TestCase):
    def test_each_job_runs_cargo_deny_as_its_own_step(self):
        # `just lint` leaves cargo-deny out (its advisory fetch is a network call); each job runs `just deny` in its own step.
        self.assertEqual(WORKFLOW.count("run: |\n          for attempt in 1 2 3; do\n            if just deny"), 2)

    def test_each_job_runs_the_eval_tests(self):
        # The workflow's header says both jobs run the same recipes, so the eval tools' tests run in each job.
        self.assertEqual(WORKFLOW.count("just test-eval"), 2)

    def test_the_workflow_holds_no_pinned_value(self):
        for name, value in PINNED.items():
            self.assertNotIn(value, WORKFLOW, f"{name} is written in ci.yml: read it from the pins step")

    def test_each_job_runs_the_pins_step_before_its_first_use(self):
        body = WORKFLOW.split("\njobs:\n", 1)[1]
        parts = re.split(r"^  ([\w-]+):\n", body, flags=re.MULTILINE)[1:]
        jobs = dict(zip(parts[0::2], parts[1::2], strict=True))
        self.assertEqual(sorted(jobs), ["linux", "windows"])
        for job, text in jobs.items():
            pins = text.find("github_files.py pins")
            self.assertNotEqual(pins, -1, job)
            uses = [i for i in (text.find(use) for use in ("env.QT_", "env.TAIKI_TOOLS", "env.AQTINSTALL_COMMIT")) if i != -1]
            self.assertLess(pins, min(uses), job)
            if "runs-on: windows" in text:
                setup = text.find("actions/setup-python")
                self.assertNotEqual(setup, -1, job)
                self.assertLess(setup, pins, job)


def crate_clippy_names(root):
    """The crates under `root` that have a clippy.toml of their own (the root's file is the one above them)."""
    return sorted(path.parent.name for path in (root / "crates").glob("*/clippy.toml"))


def repeat_problems(root, own):
    """What a crate's clippy.toml lacks of the root's settings that apply to every crate, as messages (none when it has all)."""
    keys = (
        "allow-panic-in-tests",
        "allow-print-in-tests",
        "allow-unwrap-in-tests",
        "allow-expect-in-tests",
        "allow-indexing-slicing-in-tests",
    )
    problems = [f"{key} is not the root's" for key in keys if own.get(key) != root.get(key)]
    own_types = {entry["path"] for entry in own["disallowed-types"]}
    problems.extend(
        f"the root's hash-collection ban {entry['path']} is missing"
        for entry in root["disallowed-types"]
        if entry["path"] not in own_types
    )
    own_methods = {entry["path"] for entry in own["disallowed-methods"]}
    # A path under pg_platform names an item of a crate that the crate does not load: clippy ignores it there.
    problems.extend(
        f"the root's disallowed method {entry['path']} is missing"
        for entry in root["disallowed-methods"]
        if not entry["path"].startswith("pg_platform::") and entry["path"] not in own_methods
    )
    return problems


class ClippyFiles(unittest.TestCase):
    def test_the_only_crate_clippy_file_repeats_the_root_settings(self):
        # Clippy reads a crate's own clippy.toml instead of the root's, and has no include, so a crate with one must repeat
        # the root's settings that apply everywhere. The model and the client are `no_std` and need no file; the wording
        # crate is std-based and keeps one. Any other crate-level file would drop the root's allowances and bans without a
        # sign, so the set is exact.
        self.assertEqual(crate_clippy_names(REPO), ["wording"])
        root = tomllib.loads((REPO / "clippy.toml").read_text(encoding="utf-8"))
        for crate in crate_clippy_names(REPO):
            with self.subTest(crate=crate):
                own = tomllib.loads((REPO / "crates" / crate / "clippy.toml").read_text(encoding="utf-8"))
                self.assertEqual(repeat_problems(root, own), [])

    def test_a_second_crate_clippy_file_is_seen(self):
        # The guard on the set above: a synthetic tree with one more crate-level file names it.
        with tempfile.TemporaryDirectory() as tmp:
            for name in ("wording", "extra"):
                (Path(tmp) / "crates" / name).mkdir(parents=True)
                (Path(tmp) / "crates" / name / "clippy.toml").write_text("", encoding="utf-8")
            self.assertEqual(crate_clippy_names(Path(tmp)), ["extra", "wording"])

    def test_a_repeat_that_drops_a_root_ban_is_reported(self):
        # The guard on the repeats above: a crate file without the root's temp_dir ban is a problem.
        root = tomllib.loads((REPO / "clippy.toml").read_text(encoding="utf-8"))
        own = tomllib.loads((REPO / "crates" / "wording" / "clippy.toml").read_text(encoding="utf-8"))
        own["disallowed-methods"] = [e for e in own["disallowed-methods"] if e["path"] != "std::env::temp_dir"]
        self.assertTrue(repeat_problems(root, own))


class Consumers(unittest.TestCase):
    def test_the_workflow_python_is_the_justfile_pin(self):
        # setup-python runs before the pins step, so the workflow holds the literal; this asserts it is the pinned one.
        self.assertIn(f'python-version: "{just_value("python_version")}"', WORKFLOW)

    def test_the_dockerfile_uv_default_is_the_justfile_pin(self):
        # The image's default UV_VERSION (the launcher passes the Justfile's value; a bare `docker build` uses the default).
        dockerfile = (REPO / "docker" / "Dockerfile").read_text(encoding="utf-8")
        match = re.search(r"^ARG UV_VERSION=(\S+)$", dockerfile, re.MULTILINE)
        if match is None:
            self.fail("docker/Dockerfile has no default for UV_VERSION")
        self.assertEqual(match.group(1), just_value("uv_version"))

    def test_the_container_and_the_linux_job_build_with_the_same_rustflags(self):
        # RUSTFLAGS replaces any rustflags of a cargo config, so the two Linux builds set it whole, and alike. Both keep frame
        # pointers: the Linux stack sampler walks their chain (pg-platform's a_linux_sample_climbs_a_whole_chain_of_calls).
        dockerfile = (REPO / "docker" / "Dockerfile").read_text(encoding="utf-8")
        container = re.findall(r'^\s+RUSTFLAGS="([^"]*)" \\$', dockerfile, re.MULTILINE)
        job = re.findall(r"^\s+RUSTFLAGS: (.+)$", WORKFLOW, re.MULTILINE)
        self.assertEqual(len(container), 1, container)
        self.assertEqual(len(job), 1, job)
        self.assertEqual(container[0], job[0])
        self.assertIn("-C force-frame-pointers=yes", job[0])

    def test_the_workflow_node_is_the_justfile_pin(self):
        # setup-node runs before the lint tools are set up (npm), so the workflow holds the literal too.
        self.assertIn(f'node-version: "{just_value("node_version")}"', WORKFLOW)

    def test_the_static_qt_source_is_the_pinned_version(self):
        text = (REPO / "tools" / "build_static_qt.py").read_text(encoding="utf-8")
        match = re.search(r'^QT_VERSION = "([^"]+)"', text, re.MULTILINE)
        if match is None:
            self.fail("build_static_qt.py has no QT_VERSION line")
        self.assertEqual(match.group(1), PINNED["qt_version"])

    def test_the_libjpeg_turbo_fork_is_the_commit_the_manifests_pin(self):
        # build_jpeg_turbo.py builds the libjpeg-turbo that Qt and the app both link, from the fork its root Cargo.toml
        # pins: it reads that pin rather than keeping a copy. Each manifest patches turbojpeg-sys to the same fork at its
        # rev, so every manifest must name one commit of one URL, and that commit must be the one the build reads.
        text = (REPO / "tools" / "build_jpeg_turbo.py").read_text(encoding="utf-8")
        self.assertIn('["patch"]["crates-io"]["turbojpeg-sys"]', text, "build_jpeg_turbo.py reads the pin from Cargo.toml")
        pins = {}
        for manifest in (REPO / "Cargo.toml", REPO / "eval" / "jpeg-decoders" / "Cargo.toml"):
            pin = tomllib.loads(manifest.read_text(encoding="utf-8"))["patch"]["crates-io"]["turbojpeg-sys"]
            pins[manifest.relative_to(REPO).as_posix()] = (pin["git"], pin["rev"])
        root = pins["Cargo.toml"]
        self.assertRegex(root[1], r"^[0-9a-f]{40}$")
        for name, pin in pins.items():
            with self.subTest(manifest=name):
                self.assertEqual(pin, root)

    def test_the_qml_host_and_the_env_example_name_the_pinned_kit(self):
        minor = ".".join(PINNED["qt_version"].split(".")[:2])
        cmake = (REPO / "crates" / "desktop" / "tests" / "qml_host" / "CMakeLists.txt").read_text(encoding="utf-8")
        self.assertIn(f"find_package(Qt6 {minor} ", cmake)
        example = (REPO / ".env.example").read_text(encoding="utf-8")
        self.assertIn(f"Qt/{PINNED['qt_version']}/msvc2022_64", example)


class StaticFfmpegLibraries(unittest.TestCase):
    """The FFmpeg libraries are one list, crates/video/ffmpeg-link.txt, which every consumer reads: the two Rust build scripts
    by `include_str!`, and the Python tools through pgtools.ffmpeg_link. CI and the container install each library's
    development package, so the list's libraries are the packages the image and CI's Linux job install."""

    def test_the_rust_build_scripts_read_the_shared_list(self):
        # Found by scan, not by path: the build scripts that read the list, wherever the crate split puts them.
        readers = {
            path.parent.name
            for path in (REPO / "crates").glob("*/build.rs")
            if "ffmpeg-link.txt" in path.read_text(encoding="utf-8")
        }
        self.assertLessEqual({"video", "desktop-shared"}, readers, "these build scripts must read the link list")

    def test_the_list_names_the_libraries_and_the_system_libraries(self):
        ffmpeg, system = ffmpeg_link()
        self.assertEqual(sorted(ffmpeg), ["avcodec", "avformat", "avutil", "swresample", "swscale"])
        self.assertEqual(sorted(system), ["bcrypt", "user32"])

    def test_the_image_and_ci_install_each_library_development_package(self):
        ffmpeg, _ = ffmpeg_link()
        packages = {f"lib{name}-dev" for name in ffmpeg}
        apt = (REPO / "docker" / "apt-packages.txt").read_text(encoding="utf-8")
        image = {line.split("#", 1)[0].strip() for line in apt.splitlines()}
        self.assertLessEqual(packages, image, "docker/apt-packages.txt lacks a library's development package")
        dpkg = re.search(r"dpkg-query -W -f='[^']*' ([^|\n]+)\|", WORKFLOW)
        assert dpkg is not None, "ci.yml has no dpkg-query list of the FFmpeg packages"
        self.assertLessEqual(packages, set(dpkg.group(1).split()), "ci.yml's dpkg-query lacks a library's development package")


ENV_REGISTRY = REPO / "crates" / "env" / "src" / "lib.rs"
ENV_EXAMPLE = REPO / ".env.example"
ENV_SOURCES = {".rs", ".cpp", ".h", ".hpp"}
PG_NAME = re.compile(r"\bPG_[A-Z][A-Z0-9_]*\b")
REGISTERED_SPEC = re.compile(r'Spec \{\s*name: "(PG_[A-Z0-9_]+)",\s*kind: Kind::\w+,\s*reader: Reader::(\w+),')
DOCUMENTED = re.compile(r"^#?\s*(PG_[A-Z][A-Z0-9_]*)=", re.MULTILINE)
# The test inputs of the Rust sources are constants of pg-testkit's inputs module: `pub const CONST: &str = "PG_NAME";`.
INPUTS = REPO / "crates" / "testkit" / "src" / "inputs.rs"
INPUT_CONST = re.compile(r'^pub const (\w+): &str = "(PG_[A-Z0-9_]+)";', re.MULTILINE)
INPUT_USE = re.compile(r"\binputs::(\w+)")
INPUT_CONSTANTS = dict(INPUT_CONST.findall(INPUTS.read_text(encoding="utf-8")))  # {CONSTANT: "PG_NAME"}


def _family(reason, *names):
    """Each of `names` with the one `reason` that explains the family."""
    return dict.fromkeys(names, reason)


# The names the sources use that are not the app's variables and that no Rust constant can carry, each exact and with its
# reason. A name is registered in crates/env/src/lib.rs (VARS), documented in .env.example, a constant of
# crates/testkit/src/inputs.rs (INPUT_CONSTANTS, read from that file), or one of these. The last group is what cannot be a
# constant: pg-platform's own names (pg-testkit depends on pg-platform, so pg-platform cannot use pg-testkit's module) and
# a name that C++ or Python reads. A new unlisted name fails until it is listed here or defined in inputs.rs, and a listed
# name that no source uses any more fails the rot test below.
TEST_INPUTS = {
    **_family(
        "pg-platform's child-process keys, and a stdout marker of its test helper (PG_TESTING_HELD is not a variable)",
        "PG_PLATFORM_TESTING_CHILD_PREFIX",
        "PG_PLATFORM_MOUNT_NS_TARGET",
        "PG_PLATFORM_SAMPLER_SLEEPER",
        "PG_PLATFORM_SPAWN_HELPER",
        "PG_TESTING_HELD",
    ),
    **_family(
        "a harness input, not a setting: the QML test's resource folder, read also by tools/qmltest.py and main.cpp",
        "PG_QML_RESOURCES",
    ),
}


def env_sources():
    """{name: [file, ...]} for every PG_* name in the sources under crates/."""
    found = {}
    for path in sorted((REPO / "crates").rglob("*")):
        if path.suffix not in ENV_SOURCES or not path.is_file():
            continue
        text = path.read_text(encoding="utf-8")
        for name in set(PG_NAME.findall(text)):
            found.setdefault(name, []).append(path.relative_to(REPO).as_posix())
    return found


def constant_uses():
    """The constants of the inputs module that a source names (`inputs::NAME`) outside that module."""
    used = set()
    for path in sorted((REPO / "crates").rglob("*.rs")):
        if path == INPUTS or not path.is_file():
            continue
        used.update(INPUT_USE.findall(path.read_text(encoding="utf-8")))
    return used


class EnvironmentRegistry(unittest.TestCase):
    def setUp(self):
        self.registry = dict(REGISTERED_SPEC.findall(ENV_REGISTRY.read_text(encoding="utf-8")))
        self.documented = set(DOCUMENTED.findall(ENV_EXAMPLE.read_text(encoding="utf-8")))

    def test_the_registry_is_read_from_the_source(self):
        self.assertIn("PG_HOME", self.registry)
        self.assertIn("PG_FORCE_AV1", self.registry)

    def test_every_name_the_sources_use_is_registered_documented_or_a_test_input(self):
        unknown = {}
        for name, files in env_sources().items():
            if name in self.registry or name in self.documented:
                continue
            if name in TEST_INPUTS or name in INPUT_CONSTANTS.values():
                continue
            unknown[name] = sorted(set(files))
        self.assertEqual(
            unknown,
            {},
            "add to VARS in crates/env/src/lib.rs, or to .env.example, or define it in crates/testkit/src/inputs.rs, "
            "or to TEST_INPUTS",
        )

    def test_every_test_input_is_still_used_by_a_source(self):
        # An exact list rots the way a pattern cannot: a name whose last use is gone must leave the list.
        sources = env_sources()
        unused = sorted(name for name in TEST_INPUTS if name not in sources)
        self.assertEqual(unused, [], "these TEST_INPUTS names no source uses any more: remove them")

    def test_every_input_constant_is_still_used_outside_its_module(self):
        # The constants are the same kind of list: a constant whose last use is gone must leave inputs.rs.
        used = constant_uses()
        unused = sorted(const for const in INPUT_CONSTANTS if const not in used)
        self.assertEqual(unused, [], "these inputs.rs constants no source uses any more: remove them")

    def test_every_name_a_build_script_uses_is_registered_for_the_build(self):
        # boundaries.py exempts a build script from the environment rule by its path, so the names it uses are checked
        # here instead. Its comments name variables too (desktop/build.rs, video/build.rs), so they are blanked first
        # (the literals stay: the names are string literals).
        unregistered = {}
        for path in sorted((REPO / "crates").glob("*/build.rs")):
            code = mask(path.read_text(encoding="utf-8"), keep_literals=True)
            for name in sorted(set(PG_NAME.findall(code))):
                if self.registry.get(name) != "Build":
                    unregistered.setdefault(name, []).append(path.relative_to(REPO).as_posix())
        self.assertEqual(unregistered, {}, "register these with Reader::Build in crates/env/src/lib.rs (VARS)")

    def test_every_variable_the_app_or_native_code_reads_is_documented(self):
        missing = [name for name, reader in self.registry.items() if reader in ("App", "Native") and name not in self.documented]
        self.assertEqual(missing, [], "document these in .env.example (a commented PG_NAME=value line with its meaning)")

    def test_the_cpp_flag_spellings_are_the_rust_spellings(self):
        rust = set(re.findall(r'"([^"]+)"', function_body(ENV_REGISTRY.read_text(encoding="utf-8"), "pub fn parse(")))
        # Found by content, not by path: the one C++ source that defines env_flag, wherever the crate split puts it.
        sources = [
            path for path in sorted((REPO / "crates").rglob("*.cpp")) if "bool env_flag(" in path.read_text(encoding="utf-8")
        ]
        self.assertEqual(len(sources), 1, "exactly one C++ source defines env_flag")
        cpp = set(re.findall(r'u"([^"]+)"', function_body(sources[0].read_text(encoding="utf-8"), "bool env_flag(")))
        self.assertEqual(cpp, rust, "the C++ desktop reads its flags with the same spellings as pg_env::parse")


# The binaries that keep anyhow for good. Each is the top of its stack: a failure is reported to the user as a message and
# an exit code, with context added on the way up, so a typed error there would only be matched to choose a message.
# Every library crate is typed (Phase 7), the desktop's area crates included, so anyhow-allow.txt stays empty. `desktop`
# and `gallery` have no anyhow dependency and are not here.
ANYHOW_PERMANENT = {"driver"}
ANYHOW_ALLOW = REPO / "tools" / "anyhow-allow.txt"


def depends_on_anyhow(manifest):
    """Whether the crate's manifest names anyhow in any dependency table: normal, dev, build, or a target-specific one."""
    tables = [manifest, *manifest.get("target", {}).values()]
    kinds = ("dependencies", "dev-dependencies", "build-dependencies")
    return any("anyhow" in table.get(kind, {}) for table in tables for kind in kinds)


def permanent_without_anyhow(permanent, depending):
    """The permanent crates that no longer depend on anyhow: a stale entry in ANYHOW_PERMANENT."""
    return set(permanent) - set(depending)


class AnyhowAllowlist(unittest.TestCase):
    def crates_depending(self):
        found = set()
        for manifest_path in sorted((REPO / "crates").glob("*/Cargo.toml")):
            manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
            if depends_on_anyhow(manifest):
                found.add(manifest_path.parent.name)
        return found

    def listed(self):
        lines = ANYHOW_ALLOW.read_text(encoding="utf-8").splitlines()
        return {line.strip() for line in lines if line.strip() and not line.lstrip().startswith("#")}

    def test_every_crate_that_uses_anyhow_is_listed_or_permanent(self):
        unlisted = self.crates_depending() - self.listed() - ANYHOW_PERMANENT
        self.assertEqual(
            unlisted, set(), "these crates depend on anyhow: move them to typed errors, or list them in anyhow-allow.txt"
        )

    def test_every_listed_crate_still_depends_on_anyhow(self):
        stale = self.listed() - self.crates_depending()
        self.assertEqual(stale, set(), "remove these from anyhow-allow.txt: they no longer depend on anyhow")

    def test_the_permanent_crates_are_crates(self):
        present = {path.parent.name for path in (REPO / "crates").glob("*/Cargo.toml")}
        self.assertLessEqual(ANYHOW_PERMANENT, present)

    def test_every_permanent_crate_still_depends_on_anyhow(self):
        self.assertEqual(
            permanent_without_anyhow(ANYHOW_PERMANENT, self.crates_depending()),
            set(),
            "these permanent crates no longer depend on anyhow: take them out of ANYHOW_PERMANENT",
        )

    def test_a_permanent_crate_that_drops_anyhow_is_reported(self):
        self.assertEqual(permanent_without_anyhow({"cli", "desktop"}, {"cli"}), {"desktop"})
        self.assertEqual(permanent_without_anyhow({"cli"}, {"cli", "desktop"}), set())

    def test_a_manifest_check_sees_each_table_kind(self):
        self.assertTrue(depends_on_anyhow({"dependencies": {"anyhow": {"workspace": True}}}))
        self.assertTrue(depends_on_anyhow({"dev-dependencies": {"anyhow": {"workspace": True}}}))
        self.assertTrue(depends_on_anyhow({"build-dependencies": {"anyhow": "1"}}))
        self.assertTrue(depends_on_anyhow({"target": {"cfg(unix)": {"dependencies": {"anyhow": "1"}}}}))
        self.assertFalse(depends_on_anyhow({"dependencies": {"thiserror": "2"}}))


# The crates whose code holds unsafe: each unsafe item says why with `#[expect(unsafe_code, reason)]`, and every other
# crate root forbids it (CU-005). The desktop crates with a cxx-qt bridge (`desktop` and its area crates) hold the bridges'
# generated unsafe; `desktop-core` holds none and forbids it. `platform` the system-call wrappers, `dbfile` the one call
# into SQLite's C API that rusqlite does not wrap (the page cache's db status, crates/dbfile/src/cache.rs), and `sqlite`
# the other SQLite calls rusqlite lacks (cache flush, cache writes, WAL frames: crates/sqlite/src/lib.rs).
UNSAFE_CRATES = {
    "dbfile",
    "dedup",
    "desktop",
    "desktop-gallery",
    "desktop-library",
    "desktop-media",
    "desktop-search",
    "desktop-shared",
    "platform",
    "sqlite",
    "trace",
    "video",
}
FORBID = "#![forbid(unsafe_code)]"


class UnsafePolicy(unittest.TestCase):
    def roots(self):
        found = {}
        for directory in sorted((REPO / "crates").glob("*/")):
            for name in ("src/lib.rs", "src/main.rs"):
                root = directory / name
                if root.exists():
                    found[directory.name] = root.read_text(encoding="utf-8")
                    break
        return found

    def test_every_crate_without_unsafe_forbids_it(self):
        missing = {name for name, text in self.roots().items() if name not in UNSAFE_CRATES and FORBID not in text}
        self.assertEqual(missing, set(), "these crate roots must say #![forbid(unsafe_code)] (CU-005)")

    def test_the_unsafe_crates_do_not_forbid_it(self):
        forbidding = {name for name, text in self.roots().items() if name in UNSAFE_CRATES and FORBID in text}
        self.assertEqual(forbidding, set(), "these crates hold unsafe code, so they cannot forbid it")

    def test_the_workspace_denies_unsafe_code(self):
        manifest = tomllib.loads((REPO / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertEqual(manifest["workspace"]["lints"]["rust"].get("unsafe_code"), "deny")


class AnalysisScaleRule(unittest.TestCase):
    """The analyze scale rule (the long side and the short side a decode keeps) is defined once, in pg-model
    (crates/model/src/analysis.rs: DECODE_MIN_LONG and DECODE_MIN_SHORT). The codec and the eval's Rust decoder use those
    constants; the eval's Python copy (eval/common.py's ANALYSIS_DRAFT_SIDES) is pinned to them by the golden size table
    crates/model/tests/data/jpeg_scale_golden.csv, which the Rust tests and test_benches.py also check."""

    def test_the_rule_is_one_pair_of_constants_in_pg_model(self):
        model = (REPO / "crates" / "model" / "src" / "analysis.rs").read_text(encoding="utf-8")
        self.assertEqual((_const(model, "DECODE_MIN_LONG"), _const(model, "DECODE_MIN_SHORT")), ("512", "320"))

    def test_the_eval_decoder_uses_the_pg_model_constants_and_keeps_no_copy(self):
        decoder = (REPO / "eval" / "jpeg-decoders" / "src" / "lib.rs").read_text(encoding="utf-8")
        self.assertIn("use pg_model::analysis::{DECODE_MIN_LONG, DECODE_MIN_SHORT", decoder)
        self.assertNotRegex(decoder, r"const\s+\w*(DECODE_MIN|ANALYZE_MIN)\w*\s*:")

    def test_the_python_draft_sides_are_the_pg_model_pair(self):
        common = (REPO / "eval" / "common.py").read_text(encoding="utf-8")
        match = re.search(r"^ANALYSIS_DRAFT_SIDES = \((\d+), (\d+)\)$", common, re.MULTILINE)
        if match is None:
            self.fail("eval/common.py has no ANALYSIS_DRAFT_SIDES pair")
        model = (REPO / "crates" / "model" / "src" / "analysis.rs").read_text(encoding="utf-8")
        app = (str(_const(model, "DECODE_MIN_LONG")), str(_const(model, "DECODE_MIN_SHORT")))
        self.assertEqual((match.group(1), match.group(2)), app, "eval/common.py's ANALYSIS_DRAFT_SIDES disagrees with pg-model")

    def test_the_golden_table_pins_the_python_copy_to_the_rule(self):
        golden = (REPO / "crates" / "model" / "tests" / "data" / "jpeg_scale_golden.csv").read_text(encoding="utf-8").splitlines()
        self.assertEqual(golden[0], "width,height,min_long,min_short,denom")
        rows = [tuple(int(field) for field in line.split(",")) for line in golden[1:]]
        self.assertTrue(rows, "the golden table has no rows")
        common_text = (REPO / "eval" / "common.py").read_text(encoding="utf-8")
        match = re.search(r"^ANALYSIS_DRAFT_SIDES = \((\d+), (\d+)\)$", common_text, re.MULTILINE)
        if match is None:
            self.fail("eval/common.py has no ANALYSIS_DRAFT_SIDES pair")
        python_pair = (int(match.group(1)), int(match.group(2)))
        self.assertTrue(any(row[2:4] == python_pair for row in rows), "the golden table has no row at the Python pair")
        # eval/common.py imports numpy and Pillow, which this test does not need. The rule is one pure function (its only
        # names are builtins), so its source is run alone, and every golden row is checked against it.
        tree = ast.parse(common_text)
        rule = next(node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name == "jpeg_scale_denom")
        namespace: dict = {}
        exec(compile(ast.Module(body=[rule], type_ignores=[]), "eval/common.py", "exec"), namespace)  # noqa: S102 (the repo's own function)
        denom = namespace["jpeg_scale_denom"]
        for width, height, min_long, min_short, want in rows:
            self.assertEqual(denom(width, height, min_long, min_short), want, f"{width}x{height} at {min_long},{min_short}")


class VerifyCommonIsTorchFree(unittest.TestCase):
    """The helpers a tool shares with the verifier load no torch: the modules they import from the eval folder do not
    import torch or kornia either, so a tool that needs only these helpers does not pay for them."""

    def test_no_module_it_imports_names_torch_or_kornia(self):
        eval_dir = REPO / "eval"
        for name in ("verify_common.py", "verify_types.py", "common.py"):
            text = (eval_dir / name).read_text(encoding="utf-8")
            for line in text.splitlines():
                stripped = line.strip()
                for heavy in ("torch", "kornia"):
                    self.assertFalse(
                        stripped.startswith((f"import {heavy}", f"from {heavy}")),
                        f"{name} imports {heavy}: {stripped}",
                    )


def _const(text: str, name: str) -> str:
    """The value of a `const NAME: usize = N;` declaration in Rust `text`."""
    match = re.search(rf"^(?:pub )?const {name}: usize = (\d+);", text, re.MULTILINE)
    if match is None:
        raise AssertionError(f"no const {name}")
    return match.group(1)


class ToolchainFiles(unittest.TestCase):
    """Each Dependabot directory holds its ecosystem's manifest (a directory without one is an update that cannot run), and
    the Python version file is the Justfile's pin (the same version CI and the container install)."""

    MANIFESTS: ClassVar[dict[str, tuple[str, ...]]] = {
        "cargo": ("Cargo.toml",),
        "npm": ("package.json",),
        "uv": ("pyproject.toml",),
        "pip": ("requirements.txt", "pyproject.toml"),
    }

    def test_each_dependabot_directory_holds_its_ecosystems_manifest(self):
        text = (REPO / ".github" / "dependabot.yml").read_text(encoding="utf-8")
        entries = re.findall(r"package-ecosystem:\s*(\S+)\s*\n\s*directory:\s*(\S+)", text)
        self.assertTrue(entries, "no Dependabot entries found")
        problems = []
        for ecosystem, directory in entries:
            folder = REPO / directory.lstrip("/")
            if ecosystem == "github-actions":
                found = (folder / ".github" / "workflows").is_dir()
            else:
                found = any((folder / name).is_file() for name in self.MANIFESTS[ecosystem])
            if not found:
                problems.append(f"{ecosystem} at {directory}")
        self.assertEqual(problems, [], "these Dependabot entries have no manifest to update")

    def test_the_python_version_file_is_the_justfile_pin(self):
        version = (REPO / ".python-version").read_text(encoding="utf-8").strip()
        self.assertEqual(version, just_value("python_version"))


if __name__ == "__main__":
    unittest.main()
