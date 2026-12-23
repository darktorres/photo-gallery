"""The workspace's structural rules, checked.

1. Crate layers: each crate's normal dependencies on other workspace crates are exactly the ones its line in
   `tools/crate-layers.txt` lists, and each of them is on an earlier line. A new internal edge fails until the file
   changes in the same commit, and the file's order is a layering, so the normal graph has no cycle.
2. Dev edges: the graph of every internal edge (normal, dev and build) has no cycle. A crate's tests may not depend on
   a crate that depends on it (the test helpers sit on the crates they test, below the crates whose tests use them).
3. Re-exports: a re-export in production code (a `pub use`, or a `pub(crate) use`, `pub(super) use` or any other
   visibility) names a child module of the module it is in, so a crate's public API is laid over its private layout.
   The one other form allowed is a single name (`pub(crate) use name;`) that is a `macro_rules!` of the same file. One
   that names another crate is not allowed anywhere (a crate reaches another's items through its own path, and the
   consumer names them from there), and one through `crate::` or `super::` (an item kept at an old path) is not
   allowed. One public path per item: a crate root's `pub use` names a private module, never a `pub mod` (that module
   is public under its own path, so the root would give the same items a second one). That last check reads only
   `pub` re-exports.
4. Platform code: no `cfg` on `windows`, `unix`, `target_os` or `target_family`, no `std::os::windows` or
   `std::os::unix`, and no OS crate or module (`windows_sys`, `libloading::os`), in production code outside `pg-platform`,
   except the glue in `PLATFORM_GLUE`, which must name the platform's own signatures or types. And no foreign-function
   block (`extern "system" { ... }`, `extern "C" { ... }`) outside the crates in `FOREIGN_CRATES`: pg-platform, and the
   ones that bind a native library (trace, video, desktop).

5. Environment: production code reads no variable through `std::env` (`var`, `var_os`, `vars`, `set_var` and their
   kin). A variable is read through the `pg-env` crate (`read`, `value`, `flag`, `process`), which makes an empty value
   unset everywhere and keeps the registry of `PG_*` names (`VARS`) true. A build script (`crates/<crate>/build.rs`)
   reads cargo's variables by the build protocol and is exempt by its path. The registry's reader (`process`) and the
   one write of the environment (`set`, in pg-platform's `qt_env`) are in `ENV_READERS`: only the bodies of the
   functions they name may call `std::env`.
6. Subscriber: `tracing_subscriber` is used only by pg-span (the registry lookup its tallies read), pg-log (the layers,
   the filter and the reload) and pg-testkit (the test capture). The emitting crates use `tracing`'s macros alone.
7. Logging runtime: the calls that start, attach, configure or end the log (`pg_log::pipeline::install`,
   `install_with_console`, `install_with_stderr`, `attach`, `shutdown`, `on_panic`, `set_filter`,
   `session_end_died`) are made only from the
   entry points listed in `PG_LOG_CALLERS`, each with its reason. Passing one as a function value counts as a call, and so
   does importing one, or `pg_log::pipeline` itself. Reading the log (`read`, `summary`) is not a runtime call.
8. Standard streams: `stderr()` and `stdout()` are called only from the files in `STDIO_OWNERS`, each with its reason.
   The output of a command goes through its entry point, and the emitters write through `tracing`.
9. File reads: std's opens and whole-file reads (`File::open`, `File::options`, `OpenOptions`, `fs::read`,
   `fs::read_to_string`, `fs::copy`, and a `use` of std's `read`, `read_to_string` or `copy`) appear only in the files of
   `FILE_OPENERS`, each with its reason. Every read of an original goes through pg-platform's
   `open_read_keep_times` (or its `open_path_keep_times` and `read_keep_times` forms), which leaves the file's
   last-access time alone (`docs/plans/DISK_ORDER_READS_PLAN.md` A4); a std open would update it.
10. Sizes: a size in bytes is written in the shared units, `4 * u64::MIB` in Rust (`pg_model::bytes`) and `4 * MIB` in
   Python (`tools/pgtools.py`). No shift (`4 << 20`, `bytes >> 20`), no `* 1024` or `/ 1024`, no 1,048,576 or
   1,073,741,824 spelled out, and no unit defined in another file. This rule reads every Rust and Python file of the
   repository, the tests, the examples and the evaluation projects too. A number that has such a form and is no size (a
   bit mixer, an id, a fixed-point one) is a line of `tools/size-allow.txt`, with its reason. SQLite's page cache is
   sized in bytes as well, through `pg_dbfile::set_cache_size`: no other file names `PRAGMA cache_size`, which counts KiB.

Production code is a crate's `src/` and its build script, without `#[cfg(test)]` items (an inline module, or a
`mod name;` whose file is then left out too). The test helpers are checked like the rest: pg-testkit's folders are pg-platform's
code, so the rule has no exemption for a test crate.

Usage: python tools/boundaries.py. Needs cargo (`cargo metadata --no-deps`, which reads the manifests and builds
nothing). Standard library only.
"""

import io
import json
import re
import subprocess
import sys
import tokenize
from pathlib import Path
from typing import NamedTuple

from pgtools import fail, function_body
from rustsrc import mask, split_tests

REPO = Path(__file__).resolve().parents[1]
LAYERS = REPO / "tools" / "crate-layers.txt"
SIZES_ALLOWED = REPO / "tools" / "size-allow.txt"

# Production code outside pg-platform that may name a platform, with the reason (ground rule 6).
PLATFORM_GLUE: dict[str, str] = {}

ENV_READ = re.compile(r"\benv::(var|var_os|vars|vars_os|set_var|remove_var)\b")
# The files that read the environment with `std::env` themselves, each with its reason (ground rule 5).
# Each entry names the functions whose bodies may call `std::env`, by their headers: only those bodies are exempt, so a
# stray read elsewhere in the file still fails. A build script is not listed: `is_build_script` exempts it by its path.
ENV_READERS: dict[str, tuple[str, tuple[str, ...]]] = {
    "crates/env/src/lib.rs": (
        "the registry's lookup of a variable: the one read of the process's environment (`process`)",
        ("pub fn process(",),
    ),
    "crates/platform/src/qt_env.rs": (
        "the one write of the environment (`set`): what Qt reads from it, set before the app's threads start",
        ("unsafe fn set(",),
    ),
}

PLATFORM_WORD = re.compile(r"\b(windows|unix|target_os|target_family)\b")
CFG = re.compile(r"\bcfg(?:_attr)?!?\s*\(")
STD_OS = re.compile(r"\bstd::os::(windows|unix)\b")
# The OS crates and modules that only pg-platform calls: the Win32 bindings, and libloading's per-OS loaders.
OS_CRATE = re.compile(r"\bwindows_sys\b|\blibloading::os\b")
# A foreign-function block: the OS's calls, declared by hand (`unsafe extern "system" { ... }`). `extern "C++"` and
# `extern "RustQt"` are cxx-qt's bridges, which the desktop front end holds, and are not matched.
FOREIGN_BLOCK = re.compile(r'\bextern\s+"(?:system|C)"\s*\{')
# The crates that may declare foreign-function blocks: pg-platform, and the crates that bind a native library
# themselves (trace, video) or hold the Qt front end's C shims (desktop).
FOREIGN_CRATES = {"platform", "trace", "video", "desktop", "desktop-shared"}
# A re-export: a `use` with a visibility (`pub`, `pub(crate)`, `pub(super)`, ...), its visibility and its body.
# The indentation is spaces and tabs of the item's own line: `^\s*` would rescan every blanked comment from each of its
# lines, which took minutes over the workspace.
PUB_USE = re.compile(r"^[ \t]*(pub(?:\([^)]*\))?)\s+use\s+([^;]+);", re.MULTILINE)
# A `macro_rules!` definition, whose single-name `use` (in the same file) is a re-export the rule allows.
MACRO_DEF = re.compile(r"\bmacro_rules!\s*(\w+)")
# A child module declaration, with its visibility (`pub`, `pub(crate)`, or none) and its name.
CHILD_MOD = re.compile(r"^[ \t]*(pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_]\w*)\s*[;{]", re.MULTILINE)
# A Windows-only inline module: `#[cfg(windows)]` on a `mod name {`. `cfg(any(windows, test))` is not matched: such a
# module holds pure decisions that are tested on every platform.
WINDOWS_MOD = re.compile(r"#\[cfg\(windows\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{")
# The verbatim prefix `\\?\`, in source as a raw string (`r"\\?\"`) or an escaped one (`"\\\\?\\"`); both contain this.
VERBATIM_LITERAL = re.compile(r"\\\\\?\\")
# The one file that writes the verbatim prefix: `platform::native` owns the rule that adds and strips it.
VERBATIM_OWNER = "crates/platform/src/native.rs"
# A raw read of a `PG_*` variable through std, by its literal name. Every app and build variable is read through
# `pg_env` (one rule for an empty value); build scripts are checked too, since they are not exempt from this.
RAW_PG_READ = re.compile(r'\benv::(?:var|var_os)\(\s*(?:b?"PG_)')
# The crates that may use `tracing_subscriber` (rule 6): the subscriber, the registry lookup of the emitting side, and the
# test capture. Every other crate's production code emits through `tracing`'s macros only.
SUBSCRIBER_CRATES = {"span", "log", "testkit"}
SUBSCRIBER_USE = re.compile(r"\btracing_subscriber\b")
# The files that start, attach, configure or end the logging pipeline (rule 7), each with its reason. Their functions
# are the only callers of the runtime calls: a window's panic callback is registered by `panic_log::install`, which `run`
# calls, so that file is listed too.
PG_LOG_CALLERS: dict[str, str] = {
    "crates/desktop/src/log_run.rs": "the log of the window's run: install, attach, and shutdown when `run` ends",
    "crates/driver/src/main.rs": "the driver's entry point: install, the session filter, attach, and shutdown at exit",
    "crates/desktop-core/src/panic_log.rs": (
        "the window's panic callback, registered once by `panic_log::install`, which `run` calls"
    ),
    "crates/desktop-library/src/log_model.rs": (
        "the log view's verbosity control: `set_filter` changes this session's detail, it does not start or end the log"
    ),
}
PG_LOG_NAMES = (
    "install_with_console",
    "install_with_stderr",
    "install",
    "attach",
    "shutdown",
    "on_panic",
    "set_filter",
    "session_end_died",
)
# A runtime name written with its path: called, or passed as a function value.
PG_LOG_RUNTIME = re.compile(rf"\bpg_log::(?:pipeline::)?(?:{'|'.join(PG_LOG_NAMES)})\b")
# The modules that hold the runtime names. An import of one of them, or of everything in it, lets a later short call pass.
PG_LOG_MODULES = {"pg_log", "pg_log::pipeline"}
# A `use` declaration's tree.
USE_TREE = re.compile(r"\buse\s+([^;]+);")
# A standard stream written by a call (rule 8): `io::stderr()`, `std::io::stdout()`, or a `stdout()` brought in by `use`.
STDIO_CALL = re.compile(r"\b(?:stderr|stdout)\(\)")
# The files that write a standard stream in production code (rule 8), each with its reason.
STDIO_OWNERS: dict[str, str] = {
    "crates/driver/src/main.rs": "the driver's results on stdout, its progress and errors on stderr, and the `borders` pipe",
    "crates/desktop/src/lib.rs": "the command line's refusal of a screenshot run, and the console line of a fatal error",
    "crates/desktop/src/startup.rs": "the console line of an open that failed, which the window shows too",
    "crates/platform/src/testing.rs": "the test harness's stderr line (`eprintln!` goes through libtest's capture)",
    "crates/log/src/pipeline/console.rs": "the driver's console layer: one line per admitted event, on stderr",
}


# std's opens and whole-file reads (rule 9): a call, or a `use` that brings std's `read`, `read_to_string` or `copy` in
# by its bare name.
STD_FILE_OPEN = re.compile(
    r"\bFile::(?:open|options)\s*\(|\bOpenOptions\b|\bfs::(?:read|read_to_string|copy)\s*\("
    r"|\buse\s+std::fs::(?:\{[^}]*\b(?:read|read_to_string|copy)\b[^}]*\}|(?:read|read_to_string|copy)\b)"
)
# The files whose production code opens files with std (rule 9), each with its reason: none of them reads an original.
FILE_OPENERS: dict[str, str] = {
    "crates/app/src/inbox/journal.rs": "the inbox's own journal file",
    "crates/app/src/store.rs": "the preferences file",
    "crates/app/src/yandex/replay.rs": "a recorded search's replay files",
    "crates/app/src/yandex/save.rs": "a downloaded picture, written new",
    "crates/catalog/src/fixture/state.rs": "the fixture's read of a write's temporary, for a test's state",
    "crates/catalog/src/rebuild.rs": "the catalog's own files: the copy, the kept catalog, the manifest",
    "crates/crop/src/lib.rs": "the published copy opened to set its modification time (a write, not a read)",
    "crates/dbfile/src/lock.rs": "the catalog's lock and liveness files",
    "crates/desktop-library/src/lane_model.rs": "the `--lane-rows` fixture file",
    "crates/desktop-shared/src/instance.rs": "the window's lock file in the catalog's folder",
    "crates/log/src/pipeline/read.rs": "the log's own files",
    "crates/log/src/pipeline/stacks.rs": "the log's stacks file",
    "crates/log/src/pipeline/trace.rs": "the log's trace stream",
    "crates/platform/src/append.rs": "the append-only files (logs, journals)",
    "crates/platform/src/dir.rs": "a folder entry opened, not read, for its file system's id; udev's database",
    "crates/platform/src/drive.rs": "sysfs's drive attributes",
    "crates/platform/src/file.rs": (
        "the opener itself (its plain retry and Unix opens), the temporaries, the staged writes, the copy of a link a "
        "file system refuses, and the folder syncs"
    ),
    "crates/platform/src/live.rs": "the liveness sidecars",
    "crates/platform/src/mft/windows.rs": "the raw volume, for the MFT reader",
    "crates/platform/src/mounts/points.rs": "udev's database",
    "crates/platform/src/mounts/source/linux.rs": "the mount table",
    "crates/platform/src/mounts.rs": "/proc/self/mountinfo",
    "crates/platform/src/process.rs": "/proc's files",
    "crates/platform/src/readers.rs": "the log's files, read by its viewers",
    "crates/platform/src/testing/held.rs": "the test helpers' held files",
    "crates/platform/src/testing/lock.rs": "the test folders' locks",
    "crates/spill/src/extsort.rs": "the sort's run files",
    "crates/spill/src/paged.rs": "the paged spill's file",
    "crates/spill/src/reorder.rs": "the reorder buffer's segments",
    "crates/spill/src/spill.rs": "the spill queue's and stack's segments",
    "crates/video/build.rs": "the build script's own sources and the DLLs it copies",
    "crates/writeback/src/file.rs": "the original opened to flush it after the copy into it (a write, not a read)",
}


def short(package):
    """`pg-catalog` -> `catalog`: the crate's directory name, as the other tools name it."""
    return package.removeprefix("pg-")


def metadata():
    """The workspace's crates, as {crate: {kind: {internal dependency, ...}}}, kind being normal, dev or build."""
    run = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=REPO,
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    packages = json.loads(run.stdout)["packages"]
    names = {p["name"] for p in packages}
    graph = {}
    for p in packages:
        edges = {"normal": set(), "dev": set(), "build": set()}
        for d in p["dependencies"]:
            if d["name"] in names:
                edges[d["kind"] or "normal"].add(short(d["name"]))
        graph[short(p["name"])] = edges
    return graph


def load_layers(path=LAYERS):
    """The layer file's lines in order, as [(crate, {dependency, ...}, line number)]."""
    out = []
    for number, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        crate, sep, rest = line.partition(":")
        if not sep or not crate.strip():
            raise ValueError(f"{path.name}:{number}: expected `crate: dependency dependency ...`, got {raw!r}")
        out.append((crate.strip(), set(rest.split()), number))
    return out


def check_layers(graph, layers):
    failures = []
    seen = set()
    for crate, listed, number in layers:
        if crate in seen:
            failures.append(f"{LAYERS.name}:{number}: {crate} is listed twice")
        if crate not in graph:
            failures.append(f"{LAYERS.name}:{number}: {crate} is not a crate of the workspace")
        else:
            actual = graph[crate]["normal"]
            failures.extend(f"{crate} depends on {dep}, which its line does not list" for dep in sorted(actual - listed))
            failures.extend(f"{crate}'s line lists {dep}, which it does not depend on" for dep in sorted(listed - actual))
        failures.extend(
            f"{LAYERS.name}:{number}: {crate} lists {dep}, which is not on an earlier line" for dep in sorted(listed - seen)
        )
        seen.add(crate)
    failures.extend(f"{crate} is not in {LAYERS.name}" for crate in sorted(set(graph) - seen))
    return failures


def cycles(graph):
    """The strongly connected components of the graph of every internal edge that have more than one crate (Tarjan)."""
    edges = {c: set().union(*kinds.values()) for c, kinds in graph.items()}
    index, low, stack, on_stack, out = {}, {}, [], set(), []

    def visit(v):
        index[v] = low[v] = len(index)
        stack.append(v)
        on_stack.add(v)
        for w in sorted(edges[v]):
            if w not in index:
                visit(w)
                low[v] = min(low[v], low[w])
            elif w in on_stack:
                low[v] = min(low[v], index[w])
        if low[v] == index[v]:
            group = []
            while True:
                w = stack.pop()
                on_stack.discard(w)
                group.append(w)
                if w == v:
                    break
            if len(group) > 1 or v in edges[v]:
                out.append(sorted(group))

    sys.setrecursionlimit(max(1000, 4 * len(edges)))
    for v in sorted(edges):
        if v not in index:
            visit(v)
    return out


def child_dir(path):
    """Where the files of `path`'s child modules are: next to a lib.rs, main.rs or mod.rs; else in a folder of its name."""
    if path.name in ("lib.rs", "main.rs", "mod.rs"):
        return path.parent
    return path.with_suffix("")


def production_files():
    """{file: production text} for every crate's src/ and build.rs, with comments blanked and literals kept (the rules
    read `extern "system"` and the names in a build script), and the test-only files left out: a file with
    `#![cfg(test)]`, a `mod name;` file that a test item declares, and that file's own children."""
    out, skipped = {}, set()
    for crate_dir in sorted((REPO / "crates").iterdir()):
        files = sorted(crate_dir.glob("src/**/*.rs"))
        if (crate_dir / "build.rs").exists():
            files.append(crate_dir / "build.rs")
        for path in files:
            split = split_tests(path.read_text(encoding="utf-8"), keep_literals=True)
            out[path] = split.production
            if split.test_file:
                skipped.add(path)
            for name in split.test_mods:
                skipped.update({child_dir(path) / f"{name}.rs", child_dir(path) / name / "mod.rs"})
    # A test-only module's own children are test-only too.
    return {p: t for p, t in out.items() if not any(p == s or s.with_suffix("") in p.parents for s in skipped)}


def rel(path):
    return path.relative_to(REPO).as_posix()


def crate_of(path):
    return path.relative_to(REPO).parts[1]


def check_public_paths(files):
    """A crate root's `pub use` names a private module, never a `pub mod`: a `pub mod` is public under its own path, and a
    root re-export would give its items a second one."""
    failures = []
    for path, text in files.items():
        parts = path.relative_to(REPO).parts
        if len(parts) != 4 or parts[0] != "crates" or parts[2:] != ("src", "lib.rs"):
            continue
        public = {name for vis, name in CHILD_MOD.findall(text) if vis.strip() == "pub"}
        for m in PUB_USE.finditer(text):
            if m.group(1) != "pub":
                continue
            body = re.sub(r"\s+", "", m.group(2))
            first = body.split("::", 1)[0]
            if first == "self":
                first = body.split("::")[1] if body.count("::") else ""
            if first in public:
                line = text.count("\n", 0, m.start()) + 1
                failures.append(
                    f"{rel(path)}:{line}: pub use {body}: `{first}` is a pub mod, reached by its own path; re-export it "
                    f"only from a private module"
                )
    return failures


def check_reexports(files):
    """A re-export of any visibility names a child module of its file's module, or is the single name of a
    `macro_rules!` defined in the same file. Anything else names an item from elsewhere."""
    failures = []
    for path, text in files.items():
        children = {name for _, name in CHILD_MOD.findall(text)}
        macros = set(MACRO_DEF.findall(text))
        for m in PUB_USE.finditer(text):
            vis = m.group(1)
            body = re.sub(r"\s+", "", m.group(2))
            first = body.split("::", 1)[0]
            if first == "self":
                first = body.split("::")[1] if body.count("::") else ""
            line = text.count("\n", 0, m.start()) + 1
            where = f"{rel(path)}:{line}: {vis} use {body}"
            if "::" not in body and body in macros:
                continue
            if first in ("crate", "super"):
                failures.append(f"{where}: an item re-exported from elsewhere in the crate (name it where it is)")
            elif first not in children:
                failures.append(f"{where}: another crate's item (a crate re-exports only its own modules)")
    return failures


def cfg_args(text, start):
    """The text inside the parentheses that open at `start - 1`."""
    depth = 1
    for i in range(start, len(text)):
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
            if depth == 0:
                return text[start:i]
    return text[start:]


def is_build_script(path):
    """A crate's build script, `crates/<crate>/build.rs`: it reads the environment by cargo's build protocol, not through
    the registry. test_ci_files.py checks that each `PG_*` name it uses is registered for the build."""
    return path.name == "build.rs" and path.parent.parent == REPO / "crates"


def check_env(files):
    failures = []
    for path, text in files.items():
        key = rel(path)
        if is_build_script(path):
            continue
        scanned = text
        if key in ENV_READERS:
            headers = ENV_READERS[key][1]
            try:
                for header in headers:
                    body = function_body(scanned, header)
                    # Blanked, newlines kept, so the line numbers of the other reads hold (as `production` does).
                    scanned = scanned.replace(body, re.sub(r"[^\n]", " ", body), 1)
            except ValueError as e:
                failures.append(f"{key}: a reader named in ENV_READERS is not found as written ({e}); update it")
                continue
        for m in ENV_READ.finditer(scanned):
            line = scanned.count("\n", 0, m.start()) + 1
            failures.append(f"{key}:{line}: std::env::{m.group(1)} (read it through pg_env)")
    return failures


def check_platform(files):
    failures = []
    for path, text in files.items():
        if crate_of(path) == "platform" or rel(path) in PLATFORM_GLUE:
            continue
        hits = [m.start() for m in CFG.finditer(text) if PLATFORM_WORD.search(cfg_args(text, m.end()))]
        hits += [m.start() for m in STD_OS.finditer(text)]
        hits += [m.start() for m in OS_CRATE.finditer(text)]
        if crate_of(path) not in FOREIGN_CRATES:
            hits += [m.start() for m in FOREIGN_BLOCK.finditer(text)]
        for pos in sorted(hits):
            line = text.count("\n", 0, pos) + 1
            code = text.splitlines()[line - 1].strip()
            failures.append(f"{rel(path)}:{line}: {code} (platform code belongs in pg-platform)")
    return failures


def check_windows_modules(files):
    """A Windows-only inline module of pg-platform is named `windows`, as `dir`, `drive`, `sqlite`, `picker` and the
    testing lock name theirs: each Windows implementation is found under the same name."""
    failures = []
    for path, text in files.items():
        if crate_of(path) != "platform":
            continue
        for m in WINDOWS_MOD.finditer(text):
            if m.group(1) != "windows":
                line = text.count("\n", 0, m.start()) + 1
                failures.append(f"{rel(path)}:{line}: `#[cfg(windows)] mod {m.group(1)}` (name the module `windows`)")
    return failures


def check_verbatim(files):
    """The verbatim prefix is written in one place, `platform::native`, which owns the rule that adds and strips it. Any
    other production code calls `native::plain_of`, `native::verbatim` or `native::verbatim_drive`."""
    failures = []
    for path, text in files.items():
        if rel(path) == VERBATIM_OWNER:
            continue
        for m in VERBATIM_LITERAL.finditer(text):
            line = text.count("\n", 0, m.start()) + 1
            failures.append(f"{rel(path)}:{line}: the verbatim prefix literal (call pg_platform::native, which owns it)")
    return failures


def check_raw_pg_reads(files):
    """A `PG_*` variable is read through `pg_env`, never by its literal name through `std::env`, so an empty
    value is unset everywhere. Build scripts are included (`check_env` exempts them from the general rule)."""
    failures = []
    for path, text in files.items():
        for m in RAW_PG_READ.finditer(text):
            line = text.count("\n", 0, m.start()) + 1
            failures.append(f"{rel(path)}:{line}: a raw read of a PG_ variable (read it through pg_env)")
    return failures


def check_subscriber(files):
    """Rule 6: `tracing_subscriber` only in the crates of SUBSCRIBER_CRATES."""
    failures = []
    for path, text in files.items():
        if crate_of(path) in SUBSCRIBER_CRATES:
            continue
        for m in SUBSCRIBER_USE.finditer(text):
            line = text.count("\n", 0, m.start()) + 1
            failures.append(f"{rel(path)}:{line}: tracing_subscriber (only pg-span, pg-log and pg-testkit use it)")
    return failures


def use_paths(tree):
    """The paths a `use` tree imports, its groups opened, its renames dropped and `self` read as the module it names."""
    tree = tree.strip()
    prefix, brace, group = tree.partition("{")
    if not brace:
        path = re.sub(r"\s", "", re.split(r"\s+as\s+", tree)[0]).removeprefix("::").removesuffix("::self")
        return [path] if path else []
    parts, depth, start = [], 0, 0
    body = group.rstrip().removesuffix("}")
    for at, char in enumerate(body):
        depth += {"{": 1, "}": -1}.get(char, 0)
        if char == "," and depth == 0:
            parts.append(body[start:at])
            start = at + 1
    parts.append(body[start:])
    return [path for part in parts if part.strip() for path in use_paths(prefix + part.strip())]


def imports_the_log_runtime(path):
    """Whether an import of `path` brings in a runtime name of pg-log, or a module that holds them."""
    module, _, name = path.rpartition("::")
    return path in PG_LOG_MODULES or (module in PG_LOG_MODULES and (name == "*" or name in PG_LOG_NAMES))


def check_pg_log_calls(files):
    """Rule 7: the logging pipeline's runtime calls only in the files of PG_LOG_CALLERS. Read without the strings: a
    record's target can be the same text."""
    failures = []
    for path, text in files.items():
        if rel(path) in PG_LOG_CALLERS or "pg_log" not in text:
            continue
        code = mask(text)
        starts = {m.start() for m in PG_LOG_RUNTIME.finditer(code)}
        starts |= {m.start() for m in USE_TREE.finditer(code) if any(map(imports_the_log_runtime, use_paths(m[1])))}
        for line in sorted({code.count("\n", 0, start) for start in starts}):
            shown = text.splitlines()[line].strip()
            failures.append(f"{rel(path)}:{line + 1}: {shown} (only an entry point starts the log; see PG_LOG_CALLERS)")
    return failures


def check_stdio(files):
    """Rule 8: `stderr()` and `stdout()` written only in the files of STDIO_OWNERS."""
    failures = []
    for path, text in files.items():
        if rel(path) in STDIO_OWNERS:
            continue
        for m in STDIO_CALL.finditer(text):
            line = text.count("\n", 0, m.start()) + 1
            code = text.splitlines()[line - 1].strip()
            failures.append(f"{rel(path)}:{line}: {code} (a standard stream is written by its entry point; see STDIO_OWNERS)")
    return failures


def check_file_opens(files):
    """Rule 9: std's opens and whole-file reads only in the files of FILE_OPENERS (an original is read through
    pg-platform's `open_read_keep_times`)."""
    failures = []
    for path, text in files.items():
        if rel(path) in FILE_OPENERS:
            continue
        for m in STD_FILE_OPEN.finditer(text):
            line = text.count("\n", 0, m.start()) + 1
            code = text.splitlines()[line - 1].strip()
            failures.append(
                f"{rel(path)}:{line}: {code} (an original is read through pg_platform::file::open_read_keep_times; "
                "see FILE_OPENERS)"
            )
    return failures


TEMP_IN_MEMORY = re.compile(r"\btemp_store\s*=\s*(?:MEMORY|2)\b", re.IGNORECASE)


def check_temp_store(files):
    """Temporary storage is on disk (plan §1.1, `no_memory_temp`): no `temp_store = MEMORY` in production code or in the
    catalog's SQL. Comments are blanked in `files`, so a comment that names the setting is not a use of it."""
    failures = []
    sql = {path: path.read_text(encoding="utf-8") for path in sorted(REPO.glob("crates/*/src/**/*.sql"))}
    for path, text in {**files, **sql}.items():
        for m in TEMP_IN_MEMORY.finditer(text):
            line = text.count("\n", 0, m.start()) + 1
            failures.append(f"{rel(path)}:{line}: temp_store = MEMORY (temporary storage is on disk; plan §1.1)")
    return failures


# The files that define the units (rule 10): the one of the Rust crates, and the one of the Python scripts.
UNIT_OWNERS = {"crates/model/src/bytes.rs", "tools/pgtools.py"}
# The file that sets SQLite's page cache (rule 10), and the pragma's text, in SQL or as a name given to rusqlite.
CACHE_OWNER = "crates/dbfile/src/cache.rs"
CACHE_PRAGMA = re.compile(r"(?i)\bPRAGMA\s+(?:\w+\.)?cache_size\b|\"cache_size\"")
# 1,024 as a number, with Rust's separator, suffix and float forms.
_1024 = r"1_?024(?:\.0)?(?:_?[iuf]\w+)?(?![\w.])"
# A size that is not written in the units: a number shifted left by 10 to 30 or by 40 bits (`16 << 20`), anything
# shifted by a whole unit (`bytes >> 20`), a factor or a divisor of 1,024, and a MiB or a GiB spelled out.
SIZE_FORM = re.compile(
    r"(?<![\w.])\d[\d_]*(?:_?[iu]\w+)?\s*<<\s*(?:1\d|2\d|30|40)\b"
    r"|(?:<<|>>)\s*(?:10|20|30|40)\b"
    rf"|[*/]\s*(?:\(\s*)?{_1024}|(?<![\w.]){_1024}\s*\*|\b\w*(?:mul|div)\(\s*{_1024}"
    r"|(?<![\w.])(?:1_?048_?576|1_?073_?741_?824)(?!_?\d)"
)
# A unit defined in a file of its own: a Rust constant, or a Python name at the start of a line.
UNIT_DEFINITION = re.compile(r"\bconst\s+[KMG]I?B\s*:|^[ \t]*[KMG]I?B\s*=(?!=)", re.MULTILINE)


class AllowedSize(NamedTuple):
    """A line of `size-allow.txt`: the numbers of `path` whose line holds `code` are no sizes, for `reason`."""

    path: str
    code: str
    reason: str


def load_allowed_sizes(text):
    """The entries of `size-allow.txt`: `path | code | reason`, one a line. A line of another form is an error."""
    entries = []
    for line in text.splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        parts = [part.strip() for part in line.split(" | ")]
        if len(parts) != 3 or not all(parts):
            fail(f"tools/size-allow.txt: not `path | code | reason`: {line}")
        entries.append(AllowedSize(*parts))
    return entries


def python_code(text):
    """`text` with its comments and its strings blanked, the lines kept (the expressions in an f-string are code)."""
    lines = [list(line) for line in text.splitlines(keepends=True)]
    blanked = {tokenize.COMMENT, tokenize.STRING, tokenize.FSTRING_MIDDLE}
    for token in tokenize.generate_tokens(io.StringIO(text).readline):
        if token.type not in blanked:
            continue
        (first, start), (last, end) = token.start, token.end
        for row in range(first, last + 1):
            line = lines[row - 1]
            for column in range(start if row == first else 0, end if row == last else len(line)):
                if line[column] not in "\r\n":
                    line[column] = " "
    return "".join("".join(line) for line in lines)


def repository_files():
    """{file: text} for every Rust and Python file of the repository, the ones not committed yet included."""
    listed = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "*.rs", "*.py"],
        cwd=REPO,
        capture_output=True,
        check=True,
    ).stdout.decode("utf-8")
    paths = [REPO / name for name in sorted(set(filter(None, listed.split("\0"))))]
    # A deletion that is not committed yet is still listed.
    return {path: path.read_text(encoding="utf-8") for path in paths if path.is_file()}


def size_files(texts):
    """`texts` ({file: text}) with the comments and the strings blanked."""
    return {path: mask(text) if path.suffix == ".rs" else python_code(text) for path, text in texts.items()}


def check_cache_sizes(texts):
    """Rule 10: SQLite's page cache is sized through pg-dbfile, in bytes. `PRAGMA cache_size` counts in KiB or in pages, so
    only `CACHE_OWNER` writes it. The text is in a string, so `texts` are read with their strings."""
    failures = []
    for path, text in texts.items():
        if path.suffix != ".rs" or rel(path) == CACHE_OWNER or "cache_size" not in text:
            continue
        code = mask(text, keep_literals=True)
        for m in CACHE_PRAGMA.finditer(code):
            line = code.count("\n", 0, m.start()) + 1
            failures.append(f"{rel(path)}:{line}: {m.group()} (use pg_dbfile::set_cache_size)")
    return failures


def check_sizes(files, allowed):
    """Rule 10: a size is written in the shared units, and only `UNIT_OWNERS` define them. `allowed` names the numbers
    that are no sizes, and an entry that no line needs any more is a failure too."""
    failures, used = [], set()
    for path, text in files.items():
        key = rel(path)
        if key in UNIT_OWNERS:
            continue
        lines = text.splitlines()
        found = {text.count("\n", 0, m.start()) for m in SIZE_FORM.finditer(text)}
        for at in sorted(found):
            code = lines[at].strip()
            entry = next((a for a in allowed if a.path == key and a.code in code), None)
            if entry is None:
                failures.append(f"{key}:{at + 1}: {code} (write a size in the units of pg_model::bytes or pgtools)")
            else:
                used.add(entry)
        for m in UNIT_DEFINITION.finditer(text):
            at = text.count("\n", 0, m.end())
            failures.append(f"{key}:{at + 1}: {lines[at].strip()} (the units are defined in pg_model::bytes and pgtools)")
    failures.extend(f"tools/size-allow.txt: {a.path} | {a.code}: no line needs it, remove it" for a in allowed if a not in used)
    return failures


def main():
    graph = metadata()
    files = production_files()
    texts = repository_files()
    sections = [
        ("crate layers (tools/crate-layers.txt)", check_layers(graph, load_layers())),
        ("dev edges acyclic", [f"cycle: {' -> '.join(c)}" for c in cycles(graph)]),
        ("re-exports", check_reexports(files)),
        ("one public path per item (crate roots)", check_public_paths(files)),
        ("platform code outside pg-platform", check_platform(files)),
        ("environment reads through pg-env", check_env(files)),
        ("Windows modules of pg-platform named windows", check_windows_modules(files)),
        ("temporary storage on disk (no temp_store = MEMORY)", check_temp_store(files)),
        ("verbatim prefix only in pg-platform's native module", check_verbatim(files)),
        ("PG_ variables read through pg-env (build scripts included)", check_raw_pg_reads(files)),
        ("tracing_subscriber only in span, log and testkit", check_subscriber(files)),
        ("logging pipeline started only by an entry point", check_pg_log_calls(files)),
        ("standard streams written only by their owners", check_stdio(files)),
        ("files opened with std only by their owners (originals keep their last-access time)", check_file_opens(files)),
        (
            "sizes written in the shared units (tools/size-allow.txt)",
            check_sizes(size_files(texts), load_allowed_sizes(SIZES_ALLOWED.read_text(encoding="utf-8"))),
        ),
        ("SQLite's page cache sized in bytes, through pg-dbfile", check_cache_sizes(texts)),
    ]
    failed = 0
    for title, failures in sections:
        print(f"{title}: {'ok' if not failures else f'{len(failures)} failure(s)'}")
        for f in failures:
            print(f"  {f}")
        failed += len(failures)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
