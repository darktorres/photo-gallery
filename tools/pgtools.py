"""What the repository's Python tools share: the repository's folder, the `.env` file (the Justfile loads it for recipes; a direct
run reads it here), the lint tools at CI's pins (in `.venv` and `tools/lint`, else on PATH), running a command, and the
error exit every tool uses (`fail`). Standard library only, the same on every OS.

The helpers, one line each:
- fail(message): ends the program, the message prefixed with the running script's name.
- not_set(name, how): fail for an unset environment variable, in one wording.
- checked(what, command): runs a command; a failure ends the program.
- just_value(name): a Justfile pin, read from its literal line.
- load_env_file(): the `.env` file's keys, as `just` reads them (a strict subset; see env_pairs).
- static_dir(name, option): a static build's default folder, PG_ROOT/static/<name>.
- static_build_environment(build_tools, msys): MSVC, then MSYS2's usr/bin, on PATH for a static build; returns cl.exe.
- import_msvc_environment(build_tools, toolset): MSVC's vcvars64 environment; returns cl.exe.
- ffmpeg_link(): the FFmpeg link list (crates/video/ffmpeg-link.txt): its `ffmpeg` and `system` names.
- windows_folder(variable) / windows_folder_or_none(variable): a Windows folder variable, never a guessed path.
- default_llvm_dir() / default_pin_root(): LLVM's and the Pin kit's default folders.
- QtKit, qt_problem(path, pinned), qt_kit(override): the Qt kit PG_QT_DIR names, and why it is not the pinned one.
- pkg_modversion(package): pkg-config's version of a package; a failure ends the program.
- docker_problem(): why Docker cannot run the container, or None.
- remove_tree(path): removes a folder tree (read-only files included); a failure ends the program.
- atomic_path(path) / write_text_atomic(path, text): a file replaced whole, never half-written.
- KIB, MIB, GIB: the units a size in bytes is written in (`8 * MIB`), as `pg_model::bytes` gives them to the crates.
"""

import contextlib
import hashlib
import json
import os
import re
import shutil
import sqlite3
import stat
import subprocess
import sys
import tempfile
import tomllib
from collections.abc import Callable, Iterator
from pathlib import Path
from typing import NoReturn


def fail(message: str, code: int = 1) -> NoReturn:
    """Ends the program with `message` on stderr, prefixed with the running script's file name (`sys.argv[0]`, the form
    argparse gives its own errors). Every error exit of the tools is this one: test_pgtools.py's AST test forbids a string
    `sys.exit` anywhere else, so no message names another script or none."""
    print(f"{Path(sys.argv[0]).name}: {message}", file=sys.stderr)
    raise SystemExit(code)


if sys.version_info < (3, 13):  # noqa: UP036 (the target is the floor; this guard is for an older Python)
    fail(
        f"these tools need Python 3.13 or later (this is {sys.version.split()[0]}): run them with `uv run python`, which "
        "uses the repository's pinned Python, as the Justfile does"
    )

REPO = Path(__file__).resolve().parent.parent
WINDOWS = os.name == "nt"
# The units a size in bytes is written in: the one definition of the Python scripts (eval/common.py passes them on).
# tools/boundaries.py fails on a size written as a shift or as `* 1024`.
KIB = 1024
MIB = 1024 * KIB
GIB = 1024 * MIB
# The MSVC toolset of the static builds (vcvars64 -vcvars_ver): the one place it is pinned in code.
MSVC_TOOLSET = "14.44.35207"
# The default Visual Studio Build Tools and MSYS2 folders of the static builds.
DEFAULT_BUILD_TOOLS = Path(r"C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools")
DEFAULT_MSYS = Path(r"C:\tools\msys64")


def windows_folder_or_none(variable: str) -> Path | None:
    """The folder a Windows environment variable names (%PROGRAMFILES%, %LOCALAPPDATA%), or None when it is unset."""
    value = os.environ.get(variable)
    return Path(value) if value else None


def windows_folder(variable: str) -> Path:
    """The folder a Windows environment variable names. Ends the program, naming the variable, when it is unset: a path
    is never guessed from another default."""
    folder = windows_folder_or_none(variable)
    if folder is None:
        fail(f"{variable} is not set: it names a Windows folder, which is not guessed; set it, or the tool's own variable")
    return folder


def default_llvm_dir() -> Path:
    """LLVM's default folder, %ProgramFiles%\\LLVM (the PG_LLVM_DIR default)."""
    return windows_folder("PROGRAMFILES") / "LLVM"


def default_pin_root() -> Path:
    """Intel SDE's Pin kit, %LOCALAPPDATA%\\Programs\\sde\\pinkit (the PIN_ROOT default; pin.exe is in it)."""
    return windows_folder("LOCALAPPDATA") / "Programs" / "sde" / "pinkit"


# The Qt kit folder under a Qt version: the MSVC kit on Windows, GCC elsewhere (`QT_KIT` is this OS's).
WINDOWS_QT_KIT = "msvc2022_64"
LINUX_QT_KIT = "gcc_64"
QT_KIT = WINDOWS_QT_KIT if WINDOWS else LINUX_QT_KIT


def just_value(name: str) -> str:
    """The value of NAME in the Justfile, read from its text. CI reads the pins before `just` is installed, so this cannot
    run `just --evaluate`. It takes only the one literal line `NAME := "value"`: any other right-hand side, or a second
    assignment, ends the program, so a new kind of assignment is never read wrongly."""
    assign = re.compile(rf"{re.escape(name)}\s*:=")
    lines = [line for line in (REPO / "Justfile").read_text(encoding="utf-8").splitlines() if assign.match(line)]
    if len(lines) != 1:
        fail(f"the Justfile must assign {name} exactly once, found {len(lines)}")
    match = re.fullmatch(rf'{re.escape(name)}\s*:=\s*"([^"\\]*)"\s*(?:#.*)?', lines[0])
    if not match:
        fail(f"the Justfile's {name} is not a plain double-quoted literal: {lines[0]!r}")
    return match.group(1)


# The `.env` keys: a name, then `=`. The value is read by env_value.
_ENV_KEY = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)=(.*)")


def env_value(value: str) -> str | None:
    """One `.env` value, as `just`'s dotenv loader reads it, for the strict subset this repository writes. Returns the value,
    or raises ValueError with the reason when the value is outside the subset.

    The subset: a bare value (no whitespace, `#`, quote, `$` or backslash), a double-quoted one (none of `"`, `$`, backslash
    inside), or a single-quoted one (none of `'` inside; `$` and backslash are literal in it). Anything else, and an
    unclosed quote, is refused, so a value is never read differently from `just`. An empty value is unset (None)."""
    if value == "":
        return None
    if value[0] in "\"'":
        if len(value) < 2 or value[-1] != value[0]:
            raise ValueError("an unclosed quote")
        inner = value[1:-1]
        if value[0] == "'":
            if "'" in inner:
                raise ValueError("a single quote inside single quotes")
            return inner or None
        if any(c in inner for c in '"$\\'):
            raise ValueError('a `"`, `$` or backslash inside double quotes (use single quotes for it)')
        return inner or None
    if re.search(r"""[\s#$\\"']""", value):
        raise ValueError("a space, `#`, quote, `$` or backslash in an unquoted value (quote the whole value)")
    return value


def env_pairs(path: Path) -> list[tuple[str, str | None]]:
    """The `.env` file's (key, value) pairs in order, the value None when it is empty (unset). Ends the program, naming the
    file and the line, on a line outside the subset: `export`, a line without `KEY=`, or a value env_value refuses."""
    pairs = []
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        text = line.strip()
        if not text or text.startswith("#"):
            continue
        if text.startswith("export "):
            fail(f"{path.name} line {number}: `export` is not read here (write KEY=value)")
        match = _ENV_KEY.fullmatch(text)
        if not match:
            fail(f"{path.name} line {number}: expected KEY=value, got {text!r}")
        try:
            value = env_value(match.group(2))
        except ValueError as reason:
            fail(f"{path.name} line {number}: {reason}")
        pairs.append((match.group(1), value))
    return pairs


FFMPEG_LINK = REPO / "crates" / "video" / "ffmpeg-link.txt"


def ffmpeg_link() -> tuple[list[str], list[str]]:
    """The FFmpeg link list (crates/video/ffmpeg-link.txt, which the Rust build scripts read too): the `ffmpeg` libraries, and
    the `system` libraries of the static link, each by its name without `lib` or `.lib`. Ends the program, naming the line,
    on an entry that is neither kind."""
    ffmpeg, system = [], []
    for number, line in enumerate(FFMPEG_LINK.read_text(encoding="utf-8").splitlines(), 1):
        words = line.split("#", 1)[0].split()
        if not words:
            continue
        if len(words) != 2 or words[0] not in ("ffmpeg", "system"):
            fail(f"{FFMPEG_LINK.name} line {number}: expected `ffmpeg NAME` or `system NAME`, got {line.strip()!r}")
        (ffmpeg if words[0] == "ffmpeg" else system).append(words[1])
    return ffmpeg, system


def load_env_file() -> None:
    """Sets the keys of the repository's `.env` that the environment does not set (a variable already set wins), and never an
    empty one (env_pairs). The container (docker/Dockerfile sets PG_CONTAINER) loads none: its `.env` is this machine's
    Windows paths, and the container has its own environment."""
    env_file = REPO / ".env"
    if os.environ.get("PG_CONTAINER") or not env_file.is_file():
        return
    for key, value in env_pairs(env_file):
        if value is not None and key not in os.environ:
            os.environ[key] = value


def venv_exe(name: str) -> Path:
    """A program of the repository's `.venv` (its `Scripts` folder on Windows, `bin` elsewhere)."""
    folder = "Scripts" if WINDOWS else "bin"
    return REPO / ".venv" / folder / (name + ".exe" if WINDOWS else name)


LINT_DIR = REPO / "tools" / "lint"


def lint_pins() -> dict[str, str]:
    """The versions CI installs: ruff (the `lint` group of pyproject.toml) and markdownlint-cli (package-lock.json)."""
    pins = {}
    group = tomllib.loads((REPO / "pyproject.toml").read_text(encoding="utf-8"))["dependency-groups"]["lint"]
    for requirement in group:
        match = re.match(r"^ruff==(\S+)$", requirement)
        if match:
            pins["ruff"] = match.group(1)
    lock = json.loads((LINT_DIR / "package-lock.json").read_text(encoding="utf-8"))
    pins["markdownlint"] = lock["packages"]["node_modules/markdownlint-cli"]["version"]
    if "ruff" not in pins:
        fail("the lint group of pyproject.toml pins no ruff version")
    return pins


def lint_tool(name: str) -> str | None:
    """The lint tool `name`: ruff from `.venv`, markdownlint from `tools/lint`'s node_modules, else whichever is on PATH."""
    if name == "ruff" and venv_exe("ruff").is_file():
        return str(venv_exe("ruff"))
    if name == "markdownlint":
        local = LINT_DIR / "node_modules" / ".bin" / ("markdownlint.cmd" if WINDOWS else "markdownlint")
        if local.is_file():
            return str(local)
    return shutil.which(name)


def import_msvc_environment(build_tools: Path, toolset: str | None = None) -> str:
    """Sets this process's environment for MSVC's command line (vcvars64.bat, with the toolset when one is given) and returns
    the path of its cl.exe. With a toolset, cl.exe must be that toolset's. Windows only. A failure ends this program."""
    vcvars = build_tools / "VC" / "Auxiliary" / "Build" / "vcvars64.bat"
    if not vcvars.is_file():
        fail(f"vcvars64.bat not found: {vcvars} (Visual Studio Build Tools, see the pins)")
    pin = f" -vcvars_ver={toolset}" if toolset else ""
    # A string, not a list: a list would have its quotes escaped with backslashes, which cmd.exe does not read. The console
    # is switched to UTF-8 first, so `set` writes its values in the code page the dump is decoded with (not the locale's).
    dump = subprocess.run(
        f'cmd.exe /d /c "chcp 65001 >nul && ""{vcvars}"{pin} >nul 2>nul && set"',
        capture_output=True,
        check=False,
    )
    if dump.returncode != 0:
        fail(f"vcvars64.bat failed (exit {dump.returncode})")
    for line in dump.stdout.decode("utf-8", errors="replace").splitlines():
        key, sep, value = line.partition("=")
        if sep and key:
            os.environ[key] = value
    cl = shutil.which("cl.exe")
    if cl is None:
        fail("cl.exe is not on PATH after vcvars64.bat")
    if toolset and f"\\{toolset}\\" not in cl:
        fail(f"cl.exe is not toolset {toolset}: {cl}")
    return cl


def static_build_environment(build_tools: Path, msys: Path) -> str:
    """Sets this process up for a static build (FFmpeg, Qt): MSVC's environment for MSVC_TOOLSET, then PATH with cl.exe's
    folder first, MSYS2's usr\\bin second (FFmpeg's configure and Qt's Perl), then the rest. MSYS2's own link (coreutils)
    would otherwise shadow MSVC's link.exe, so MSVC's folder comes before it. Returns cl.exe's path. Ends the program when
    MSYS2 is not at `msys`. Windows only."""
    msys_bin = msys / "usr" / "bin"
    if not msys_bin.is_dir():
        fail(f"MSYS2 not found at {msys} (its usr\\bin is missing); see the pins, or pass --msys")
    cl = import_msvc_environment(build_tools, MSVC_TOOLSET)
    os.environ["PATH"] = os.pathsep.join([str(Path(cl).parent), str(msys_bin), os.environ.get("PATH", "")])
    os.environ["MSYS2_PATH_TYPE"] = "inherit"
    return cl


def not_set(name: str, how: str) -> NoReturn:
    """Ends the program: the environment variable `name` is not set. `how` says what to give it, and where (the environment
    or the repository's `.env`). Every tool words this one message the same way."""
    fail(f"{name} is not set: {how}")


def static_dir(name: str, option: str) -> Path:
    """A static build's default folder, PG_ROOT's `static/<name>` (static builds go under the tools' root folder, not the
    app's data folder). Ends the program with the one message when PG_ROOT is not set: `option` is the flag that gives the
    folder instead (`--work`, ...)."""
    root = os.environ.get("PG_ROOT")
    if not root:
        not_set("PG_ROOT", f"pass {option}, or set it in .env to the tools' root folder (static/ goes under it)")
    return Path(root) / "static" / name


# What PG_QT_DIR is set to, for `not_set`: the words every tool that needs the Qt kit gives.
QT_DIR_HOW = "point it at the Qt kit folder (the one with bin and lib), in the environment or in .env"


class QtKit:
    """The Qt kit folder that PG_QT_DIR (or a --qt argument) names. Its tools are read from its bin folder, then its libexec
    (Linux keeps qmlcachegen there), never from PATH."""

    def __init__(self, root: Path) -> None:
        self.root = root

    def tool(self, name: str) -> Path:
        """The kit's tool `name` (`.exe` on Windows). Ends the program when neither folder holds it."""
        exe = name + (".exe" if WINDOWS else "")
        for folder in ("bin", "libexec"):
            tool = self.root / folder / exe
            if tool.is_file():
                return tool
        fail(f"{exe} is not in {self.root / 'bin'} or {self.root / 'libexec'}: PG_QT_DIR must be the Qt kit folder")


def qt_problem(path: str, pinned: str) -> str | None:
    """Why `path` (PG_QT_DIR's value, or a --qt argument) is not the pinned Qt kit, as the message every tool gives; None when
    it is. The kit's own version is asked of its qmake, not read from its folder name: a kit renamed to the pinned folder is
    still the wrong kit."""
    if not path:
        return f"PG_QT_DIR is not set: {QT_DIR_HOW}; the Justfile pins Qt {pinned} {QT_KIT} (PG_QT_DIR=<path>/{pinned}/{QT_KIT})"
    qmake = Path(path) / "bin" / ("qmake.exe" if WINDOWS else "qmake")
    if not qmake.is_file():
        return f"no {qmake.name} in {qmake.parent}: PG_QT_DIR must be the Qt {pinned} {QT_KIT} kit"
    query = subprocess.run([str(qmake), "-query", "QT_VERSION"], capture_output=True, text=True, check=False)
    found = query.stdout.strip()
    if query.returncode != 0 or found != pinned:
        return (
            f"{qmake} reports Qt {found or 'nothing'}, the Justfile pins Qt {pinned}: PG_QT_DIR must be the {pinned} {QT_KIT} kit"
        )
    return None


def qt_kit(override: str | None = None) -> QtKit:
    """The Qt kit that `override` (a --qt argument) or else PG_QT_DIR names, checked against the Justfile's pin. Ends the
    program with qt_problem's message when it is not that kit."""
    value = override or os.environ.get("PG_QT_DIR", "")
    problem = qt_problem(value, just_value("qt_version"))
    if problem:
        fail(problem)
    return QtKit(Path(value))


def pkg_modversion(package: str) -> str:
    """The version pkg-config reports for `package`. Ends the program, naming the package, when pkg-config cannot answer
    (not installed, or the package not found): a build that links the package cannot go on without its version."""
    try:
        result = subprocess.run(["pkg-config", "--modversion", package], capture_output=True, text=True, check=False)
    except FileNotFoundError:
        fail(f"pkg-config is not installed: it is needed for the version of {package}")
    version = result.stdout.strip()
    if result.returncode != 0 or not version:
        fail(f"pkg-config cannot give the version of {package}: {result.stderr.strip() or 'no version printed'}")
    return version


def docker_problem() -> str | None:
    """Why the container cannot run, as the advice every tool gives: Docker is not on PATH, or its daemon does not answer
    (`docker version`). None when Docker can run a container."""
    if shutil.which("docker") is None:
        return "not on PATH: install Docker Desktop"
    if subprocess.run(["docker", "version"], capture_output=True, check=False).returncode != 0:
        return "not running: start Docker Desktop"
    return None


def _clear_read_only(function: Callable[[str], object], path: str, error: BaseException) -> None:
    """rmtree's error handler: a read-only file (git's object files on Windows) is made writable and removed again. Any other
    error is raised, so the removal fails rather than leaving the folder behind."""
    if isinstance(error, PermissionError) and not os.access(path, os.W_OK):
        Path(path).chmod(stat.S_IWRITE)
        function(path)
        return
    raise error


def remove_tree(path: Path) -> None:
    """Removes the folder `path` and everything in it, read-only files too; nothing when it is absent. A removal that fails
    ends the program, naming the error: a stale result or catalog must not be left behind and read as current."""
    if not path.exists() and not path.is_symlink():
        return
    try:
        shutil.rmtree(path, onexc=_clear_read_only)
    except OSError as error:
        fail(f"could not remove {path}: {error}")


@contextlib.contextmanager
def atomic_path(path: Path) -> Iterator[Path]:
    """A unique temporary file beside `path` (the same folder, so the replace stays on one volume). The block writes it; when
    the block completes, it replaces `path` in one step (os.replace). When the block fails, the temporary file is removed
    and `path` keeps what it had. Write the completion markers of a run after the data they mark, each one with this too."""
    path = Path(path)
    descriptor, name = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.", suffix=".tmp")
    os.close(descriptor)
    temporary = Path(name)
    try:
        yield temporary
        temporary.replace(path)
    except BaseException:
        temporary.unlink(missing_ok=True)
        raise


def write_text_atomic(path: Path, text: str) -> None:
    """Writes `text` to `path` (UTF-8) whole: a reader sees the old file or the new one, never a part of it (atomic_path)."""
    with atomic_path(path) as temporary:
        temporary.write_text(text, encoding="utf-8")


def checked(what: str, command: list[str], log: Path | None = None, cwd: Path | None = None) -> None:
    """Runs `command`, its output in `log` when given; a failure ends this program."""
    if log is None:
        result = subprocess.run(command, cwd=cwd, check=False)
    else:
        with log.open("w", encoding="utf-8") as file:
            result = subprocess.run(command, cwd=cwd, stdout=file, stderr=subprocess.STDOUT, check=False)
    if result.returncode != 0:
        fail(f"{what} failed (exit {result.returncode})")


def function_body(text: str, header: str) -> str:
    """The text of the function that starts with `header`, up to its closing brace at the start of a line (the static
    checks read a function's body by its signature). Raises ValueError when the header is not in `text`, or it has no
    closing brace: a drifted signature, which the caller reports."""
    start = text.index(header)
    end = text.index("\n}", start)
    return text[start:end]


def sha256(path: Path) -> str:
    """The file's SHA-256 in upper case, as the pins and the manifests write it."""
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(MIB), b""):
            digest.update(chunk)
    return digest.hexdigest().upper()


# The upcase table the catalog's Windows name key maps each UTF-16 unit through (`pg_model::upcase`), as generated.
UPCASE_TABLE = REPO / "crates" / "model" / "src" / "upcase_table.rs"


def catalog_name_key(rules: str) -> Callable[[bytes | str | None], bytes | None]:
    """The catalog's `path_name_key` SQL function under `rules` (its `meta.path_rules`): the catalog's name index
    (`files_mn`) is on it, so a connection that writes file rows, or remakes the indexes (`VACUUM INTO`), registers it, as
    `pg_query::register_functions` does. POSIX: the exact bytes. Windows: each BMP character upcased through the table,
    as WTF-8; a supplementary character, an encoded surrogate and a stray byte are kept
    (`pg_model::name::Name::push_upcase`). A name is a blob; text (which the app never writes) is read as its UTF-8, and
    anything else has no key."""

    def as_bytes(name: bytes | str | None) -> bytes | None:
        if isinstance(name, str):
            return name.encode("utf-8", "surrogatepass")
        return name if isinstance(name, bytes) else None

    if rules != "windows":
        return as_bytes
    pairs = {
        int(a, 16): int(b, 16) for a, b in re.findall(r"\(0x([0-9A-Fa-f]+), 0x([0-9A-Fa-f]+)\)", UPCASE_TABLE.read_text("utf-8"))
    }

    def key(value: bytes | str | None) -> bytes | None:
        name = as_bytes(value)
        if name is None:
            return None
        out = bytearray()
        i = 0
        while i < len(name):
            lead = name[i]
            width = 1 if lead < 0x80 else 2 if lead >> 5 == 0b110 else 3 if lead >> 4 == 0b1110 else 4
            try:
                text = name[i : i + width].decode("utf-8", "surrogatepass")
            except UnicodeDecodeError:
                text = ""
            if len(text) != 1:
                # Not a character: a stray byte, kept.
                out.append(lead)
                i += 1
                continue
            point = ord(text)
            if point < 0x10000 and not 0xD800 <= point <= 0xDFFF:
                out += chr(pairs.get(point, point)).encode("utf-8")
            else:
                out += name[i : i + width]
            i += width
        return bytes(out)

    return key


def register_catalog_functions(conn: sqlite3.Connection) -> None:
    """Registers the catalog's `path_name_key` on `conn`, under the rules its main database records."""
    rules = conn.execute("SELECT value FROM meta WHERE key = 'path_rules'").fetchone()[0]
    conn.create_function("path_name_key", 1, catalog_name_key(rules), deterministic=True)


def run(cmd: list[str], env: dict[str, str] | None = None, quiet: bool = False, cwd: Path = REPO) -> None:
    """Runs `cmd` in `cwd` (the repository by default), printing it first; a failing command ends this program with its exit
    status. `quiet` discards its output (for a check whose output is only data, such as `cargo metadata`)."""
    print("+ " + " ".join(cmd), flush=True)
    result = subprocess.run(cmd, cwd=cwd, env=env, check=False, stdout=subprocess.DEVNULL if quiet else None)
    if result.returncode != 0:
        sys.exit(result.returncode)
