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
   kin). A variable is read through pg-platform's `env` module (`read`, `value`, `flag`, `process`), which makes an
   empty value unset everywhere and keeps the registry of `PG_*` names (`VARS`) true. A build script
   (`crates/<crate>/build.rs`) reads cargo's variables by the build protocol and is exempt by its path. Pg-platform's
   own two environment functions (the reader and the one write) are in `ENV_READERS`: only the bodies of the functions
   it names may call `std::env`.

Production code is a crate's `src/` and its build script, without `#[cfg(test)]` items (an inline module, or a
`mod name;` whose file is then left out too). The test helpers are checked like the rest: pg-testkit's folders are pg-platform's
code, so the rule has no exemption for a test crate.

Usage: python tools/boundaries.py. Needs cargo (`cargo metadata --no-deps`, which reads the manifests and builds
nothing). Standard library only.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

from pgtools import function_body
from rustsrc import split_tests

REPO = Path(__file__).resolve().parents[1]
LAYERS = REPO / "tools" / "crate-layers.txt"

# Production code outside pg-platform that may name a platform, with the reason (ground rule 6).
PLATFORM_GLUE: dict[str, str] = {}

ENV_READ = re.compile(r"\benv::(var|var_os|vars|vars_os|set_var|remove_var)\b")
# The files that read the environment with `std::env` themselves, each with its reason (ground rule 5).
# Each entry names the functions whose bodies may call `std::env`, by their headers: only those bodies are exempt, so a
# stray read elsewhere in the file still fails. A build script is not listed: `is_build_script` exempts it by its path.
ENV_READERS: dict[str, tuple[str, tuple[str, ...]]] = {
    "crates/platform/src/env.rs": (
        "the registry's two environment functions: the lookup of a variable, and the one write (`set_process`)",
        ("pub fn process(", "pub(crate) unsafe fn set_process("),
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
FOREIGN_CRATES = {"platform", "trace", "video", "desktop"}
# A re-export: a `use` with a visibility (`pub`, `pub(crate)`, `pub(super)`, ...), its visibility and its body.
PUB_USE = re.compile(r"^\s*(pub(?:\([^)]*\))?)\s+use\s+([^;]+);", re.MULTILINE)
# A `macro_rules!` definition, whose single-name `use` (in the same file) is a re-export the rule allows.
MACRO_DEF = re.compile(r"\bmacro_rules!\s*(\w+)")
# A child module declaration, with its visibility (`pub`, `pub(crate)`, or none) and its name.
CHILD_MOD = re.compile(r"^\s*(pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_]\w*)\s*[;{]", re.MULTILINE)
# A Windows-only inline module: `#[cfg(windows)]` on a `mod name {`. `cfg(any(windows, test))` is not matched: such a
# module holds pure decisions that are tested on every platform.
WINDOWS_MOD = re.compile(r"#\[cfg\(windows\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{")
# The verbatim prefix `\\?\`, in source as a raw string (`r"\\?\"`) or an escaped one (`"\\\\?\\"`); both contain this.
VERBATIM_LITERAL = re.compile(r"\\\\\?\\")
# The one file that writes the verbatim prefix: `platform::native` owns the rule that adds and strips it.
VERBATIM_OWNER = "crates/platform/src/native.rs"
# A raw read of a `PG_*` variable through std, by its literal name. Every app and build variable is read through
# `pg_platform::env` (one rule for an empty value); build scripts are checked too, since they are not exempt from this.
RAW_PG_READ = re.compile(r'\benv::(?:var|var_os)\(\s*(?:b?"PG_)')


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
            failures.append(f"{key}:{line}: std::env::{m.group(1)} (read it through pg_platform::env)")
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
    """A `PG_*` variable is read through `pg_platform::env`, never by its literal name through `std::env`, so an empty
    value is unset everywhere. Build scripts are included (`check_env` exempts them from the general rule)."""
    failures = []
    for path, text in files.items():
        for m in RAW_PG_READ.finditer(text):
            line = text.count("\n", 0, m.start()) + 1
            failures.append(f"{rel(path)}:{line}: a raw read of a PG_ variable (read it through pg_platform::env)")
    return failures


def main():
    graph = metadata()
    files = production_files()
    sections = [
        ("crate layers (tools/crate-layers.txt)", check_layers(graph, load_layers())),
        ("dev edges acyclic", [f"cycle: {' -> '.join(c)}" for c in cycles(graph)]),
        ("re-exports", check_reexports(files)),
        ("one public path per item (crate roots)", check_public_paths(files)),
        ("platform code outside pg-platform", check_platform(files)),
        ("environment reads through pg-platform", check_env(files)),
        ("Windows modules of pg-platform named windows", check_windows_modules(files)),
        ("verbatim prefix only in pg-platform's native module", check_verbatim(files)),
        ("PG_ variables read through pg-platform (build scripts included)", check_raw_pg_reads(files)),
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
