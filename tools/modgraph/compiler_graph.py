"""The compiler's module graph: `cargo modules dependencies` for each library crate, and its module-level cycle groups.

Runs on the target of the current machine (Windows on the host; Linux in the pg-dev container). For each library crate
it writes the DOT graph to OUT/<crate>.dot, maps each item to its enclosing module (the "uses" edges only), and each
member of an impl to the file of its impl block (cargo-modules names the member under its type, which may live in
another module: see impl_home), and prints the cycle groups (strongly connected components with more than one module).
cargo-modules cannot see the
cxx-qt bridge modules, so the text scan (module_graph.py) covers those; `just modgraph` runs both.

A crate's graph is reused, without calling cargo-modules, when nothing that shapes it has changed: the crate's own
files, the workspace manifest and toolchain file, cargo-modules' version, rustc's version and the target. Each cargo
call costs seconds even when everything is built, so a warm run of all crates would otherwise take minutes.
The key is stored beside the DOT as OUT/<crate>.key; a failed call removes it. `--fresh` ignores the cache.

A group that is not on the allowlist (tools/modgraph-allow.txt, for this target) fails the run; see allowlist.py.
Usage: python tools/modgraph/compiler_graph.py [--fresh] [OUT_DIR]   (default: target/modgraph/cargo-modules)
"""

import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

from allowlist import check_all, target_source
from module_graph import REPO, is_test_file, production_text, sccs
from module_graph import module_of as file_module

DEFAULT_OUT = REPO / "target" / "modgraph" / "cargo-modules"
NODE = re.compile(r'^\s*"([^"]+)" \[label="([^"]*)"', re.MULTILINE)
# cargo-modules labels each edge "uses" or "owns" (a module's containment of its items). Only "uses" are dependencies.
# The "owns" edges stay in the output, because without them cargo-modules drops a module that has no "uses" edge, and
# its items would then be counted as the crate root's.
EDGE = re.compile(r'"([^"]+)" -> "([^"]+)" \[label="(\w+)"')


def library_packages():
    """The workspace's packages with a library target, as (name, folder) pairs."""
    meta = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=REPO,
        capture_output=True,
        text=True,
        check=True,
    )
    return [
        (p["name"], Path(p["manifest_path"]).parent)
        for p in json.loads(meta.stdout)["packages"]
        if any("lib" in t["kind"] for t in p["targets"])
    ]


def normal_pg_deps(manifest):
    """The workspace's crates a parsed Cargo.toml lists under its normal [dependencies] (dev and build dependencies are not
    included); the names start with pg-."""
    return [name for name in manifest.get("dependencies", {}) if name.startswith("pg-")]


def tool_versions():
    """What shapes every graph besides the crate's files: cargo-modules, rustc, and the target."""
    cm = subprocess.run(["cargo", "modules", "--version"], capture_output=True, text=True, check=True)
    rustc = subprocess.run(["rustc", "-V"], capture_output=True, text=True, check=True)
    return f"{cm.stdout.strip()}|{rustc.stdout.strip()}|{target_source()}"


def source_key(name, folder, tools):
    """The key of one crate's graph: its files (not `target/`), the workspace manifest and toolchain, and the tools."""
    digest = hashlib.sha256()
    digest.update(f"{name}\0{tools}\0".encode())
    for shared in ("Cargo.toml", "rust-toolchain.toml"):
        path = REPO / shared
        if path.exists():
            digest.update(f"{shared}\0".encode() + path.read_bytes() + b"\0")
    for path in sorted(folder.rglob("*")):
        rel = path.relative_to(folder)
        if path.is_file() and "target" not in rel.parts:
            digest.update(rel.as_posix().encode() + b"\0" + path.read_bytes() + b"\0")
    return digest.hexdigest()


def graph_of(crate):
    """The crate's module graph as DOT text, or raises with cargo-modules' error."""
    run = subprocess.run(
        [
            "cargo",
            "modules",
            "dependencies",
            "--package",
            crate,
            "--lib",
            "--no-externs",
            "--no-sysroot",
        ],
        check=False,
        cwd=REPO,
        capture_output=True,
        text=True,
    )
    if run.returncode != 0:
        raise RuntimeError(run.stderr.strip() or f"cargo modules exited with {run.returncode}")
    return run.stdout


def crate_sources(folder):
    """The crate's production files, as (module, text) with the test items and the comments blanked."""
    sources = []
    for path in sorted((folder / "src").rglob("*.rs")):
        rel = path.resolve().relative_to(REPO).as_posix()
        if not is_test_file(rel):
            sources.append((file_module(rel), production_text(path.read_text(encoding="utf-8"))))
    return sources


def impl_home(member, owner, sources):
    """The module of the one production file that defines `member` and has an `impl` naming `owner`, or None when there
    is no such file or more than one. An inherent method is written in the file of its impl block, which can be another
    module than its type's; cargo-modules names it under the type, so the impl's file is where it is placed. When the
    file cannot be told, the caller keeps the type's module."""
    define = re.compile(rf"\b(?:fn|const|static|type)\s+{re.escape(member)}\b")
    impl = re.compile(rf"\bimpl\b[^{{;]*\b{re.escape(owner)}\b")
    homes = {mod for mod, text in sources if define.search(text) and impl.search(text)}
    return homes.pop() if len(homes) == 1 else None


def cycle_groups(dot, crate, sources):
    """The module-level cycle groups of one crate's DOT graph, and the number of module edges. `sources` are the crate's
    production files (see crate_sources)."""
    prefix = crate.replace("-", "_")

    def name(node):
        return node.replace(prefix, "", 1).lstrip(":")

    kinds = {name(node): label for node, label in NODE.findall(dot)}
    modules = {n for n, label in kinds.items() if "mod|" in label or n == ""}

    def module_of(item):
        parts = item.split("::") if item else []
        # The longest prefix of the item that is a module (the crate root, "", always is one).
        k = max(i for i in range(len(parts) + 1) if "::".join(parts[:i]) in modules)
        candidate = "::".join(parts[:k])
        if k >= len(parts) - 1:
            return candidate
        # A member of a type (a method, a constant): in the file of the impl that defines it, when that is unique.
        # A file that is not a module of the compiled crate (it is not declared by any `mod`) cannot be a home.
        home = impl_home(parts[-1], parts[-2], sources)
        return home if home in modules else candidate

    edges = {}
    for a, b, label in EDGE.findall(dot):
        if label != "uses":
            continue
        ma, mb = module_of(name(a)), module_of(name(b))
        if ma != mb:
            edges[(ma, mb)] = 1
    return sccs(modules, edges), len(edges)


def cached_dot(out, crate, key):
    """The crate's DOT from the last run, when its stored key is this one; None when it must be made again."""
    dot_file, stamp = out / f"{crate}.dot", out / f"{crate}.key"
    if dot_file.exists() and stamp.exists() and stamp.read_text(encoding="utf-8") == key:
        return dot_file.read_text(encoding="utf-8")
    return None


def main():
    args = sys.argv[1:]
    fresh = "--fresh" in args
    positional = [a for a in args if not a.startswith("--")]
    out = Path(positional[0]) if positional else DEFAULT_OUT
    out.mkdir(parents=True, exist_ok=True)
    tools = tool_versions()
    failed = []
    groups_total = 0
    reused = 0
    by_crate = {}
    for crate, folder in library_packages():
        key = source_key(crate, folder, tools)
        dot = None if fresh else cached_dot(out, crate, key)
        if dot is None:
            try:
                dot = graph_of(crate)
            except RuntimeError as err:
                (out / f"{crate}.key").unlink(missing_ok=True)
                failed.append(crate)
                print(f"{crate}: cargo-modules failed: {err}")
                continue
            (out / f"{crate}.dot").write_text(dot, encoding="utf-8")
            (out / f"{crate}.key").write_text(key, encoding="utf-8")
        else:
            reused += 1
        groups, edges = cycle_groups(dot, crate, crate_sources(folder))
        groups_total += len(groups)
        print(f"{crate}: {edges} module edges, {len(groups)} cycle group(s)")
        for group in groups:
            print("   group:", " <-> ".join(sorted(x or "(crate root)" for x in group)))
        by_crate[crate.removeprefix("pg-")] = [[x or "(crate root)" for x in group] for group in groups]
    print(f"compiler graph: {groups_total} cycle group(s); DOT files in {out} ({reused} from the cache)")
    if failed:
        print("cargo-modules failed for: " + ", ".join(failed))
        sys.exit(1)
    failures = check_all(target_source(), by_crate)
    print(f"compiler graph ({target_source()}): {failures} group(s) not on the allowlist, or stale entries")
    if failures:
        sys.exit(1)


if __name__ == "__main__":
    main()
