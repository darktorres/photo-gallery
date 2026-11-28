"""Build the intra-crate module graph: which module refers to which, per crate.

Nodes are the modules: each source file under crates/<crate>/src (its module path comes from the file layout), and
each inline `mod name { ... }` block inside a file (its path is the file's, then the block's name). Edges come from
`crate::`, `super::` and `self::` paths in production code, from paths that start with a child module of the current
module (edition 2018+ allows `browse::read::X` in browse.rs without `crate::`), and from the brace and glob re-export
forms (`pub use child::{A, B};`, `pub use child::*;`).

A path that reaches a name a module binds with a private `use` (not `pub use`) is an edge to the module the name comes
from, as the compiler resolves it: a private import is the module's own binding, not an item of it. The case it is for
is cxx-qt's: a bridge must name its backing struct as `super::T` (cxx-qt-gen, foreignmod.rs), so `x.rs` binds it with
`use state::XRust;` and the bridge's `super::XRust` is an edge to `x::state`, not back to `x`.

Test-only code is excluded: whole files named tests.rs (or under a tests/ folder), and everything from a file's first
`#[cfg(test)]` item (the rule `rustsrc.split_tests` states, shared with the other modgraph tools), which is blanked before
scanning. Comments and literals are blanked too, so a `//` inside a string does not end a line's code.

Usage: python tools/modgraph/module_graph.py [OUT_DIR]   (default: target/modgraph)
Writes graph.json, summary.json, and one <crate>.dot per crate. Standard library only.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

# tools/, for rustsrc: Python puts only this script's own folder on the path.
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from allowlist import check_all

from rustsrc import split_tests

REPO = Path(__file__).resolve().parents[2]
OUT = Path(sys.argv[1]) if len(sys.argv) > 1 else REPO / "target" / "modgraph"

PATH = re.compile(r"\b(crate|super|self)((?:::[A-Za-z_][A-Za-z0-9_]*)+)")
BRACE = re.compile(r"\b(crate|super|self)::\{([^{}]*)\}")
BARE = re.compile(r"(?<![:\w.])([a-z_][a-z0-9_]*)((?:::[A-Za-z_][A-Za-z0-9_]*)+)")
# A child module used in the brace or glob form, as in `pub use pair::{Coverage, Pairing};` or `pub use grid::*;`.
BARE_BRACE = re.compile(r"(?<![:\w.])([a-z_][a-z0-9_]*)::(?:\{[^{}]*\}|\*)")
# A private `use` declaration (no `pub`), at the start of a line: `use state::XRust;`, `use crate::a::{b::C, D};`.
PRIVATE_USE = re.compile(r"(?m)^[ 	]*use\s+([^;]+);")


def crate_of(path):
    return path.split("/")[1]


def module_of(path):
    """crates/<c>/src/a/b.rs -> 'a::b'; lib.rs / main.rs -> ''; a/mod.rs -> 'a'."""
    rel = path.split("/src/", 1)[1]
    parts = rel[:-3].split("/")
    if parts[-1] == "mod":
        parts = parts[:-1]
    if parts in (["lib"], ["main"]):
        return ""
    return "::".join(parts)


def is_test_file(path):
    rel = path.split("/src/", 1)[1]
    return rel.endswith("tests.rs") or rel.startswith("tests/") or "/tests/" in rel


def production_text(text):
    """The production code: `text` with its test items blanked, and its comments and literals too (see `rustsrc`)."""
    return split_tests(text).production


def inline_mods(text):
    """(start, end, name) of each inline `mod name { ... }` block, by brace matching."""
    out = []
    for m in re.finditer(r"\bmod\s+([A-Za-z_]\w*)\s*\{", text):
        start = m.end() - 1
        depth = 0
        i = start
        while i < len(text):
            if text[i] == "{":
                depth += 1
            elif text[i] == "}":
                depth -= 1
                if depth == 0:
                    break
            i += 1
        out.append((start, i, m.group(1)))
    return out


def enclosing(ranges, pos):
    """The inline module names around `pos`, outermost first."""
    hits = sorted((s, name) for s, e, name in ranges if s < pos < e)
    return [name for _, name in hits]


def resolve(cur, kind, segs, modules, enc, imports=None):
    """The module a path refers to. `enc` is the inline modules the path sits in: `super` and `self` are relative
    to that inline module, so `super::Item` inside `mod qobject` in command_line.rs is command_line. With `imports`
    (module -> {name: module}), an item that its module binds by a private `use` resolves to where the name comes from."""
    effective = (cur.split("::") if cur else []) + enc
    if kind == "crate":
        base = []
    elif kind == "self":
        base = effective
    else:  # super
        base = effective[:-1]
    full = base + segs
    for n in range(len(full), 0, -1):
        cand = "::".join(full[:n])
        if cand in modules:
            if imports and n < len(full) and full[n] in imports.get(cand, {}):
                return imports[cand][full[n]]
            return cand
    # No module of that name: the item lives in the module the base names (or the root).
    b = "::".join(base)
    return b if b in modules else ""


def split_alias(entry):
    """`name as alias` -> (name, alias); `name` -> (name, name)."""
    name, _, alias = entry.partition(" as ")
    name = name.strip()
    return name, alias.strip() or name


def use_paths(body):
    """The names a `use` body binds, as (segment list, bound name): `a::b::{c::D, E as F}` -> ([a, b, c, D], D) and
    ([a, b, E], F). A `self` or a glob binds no single name, and is left out. Only the punctuation's spaces are removed,
    so the ` as ` of an alias stays whole."""
    body = re.sub(r"\s*(::|[{},])\s*", r"\1", body.strip())
    m = re.fullmatch(r"(.*?)::\{(.*)\}", body)
    if not m:
        name, alias = split_alias(body)
        return [(name.split("::"), alias)] if name and not name.endswith("*") else []
    prefix = m.group(1).split("::")
    out = []
    for entry in m.group(2).split(","):
        name, alias = split_alias(entry)
        if name and name != "self" and not name.endswith("*") and "{" not in name:
            out.append((prefix + name.split("::"), alias))
    return out


def node_id(m, chain):
    """The id of a module: its file's module path, then the inline modules around it (`chain`, outermost first)."""
    return "::".join((m.split("::") if m else []) + chain)


def analyse_crate(crate_files):
    """Module nodes and edges of one crate. Each inline `mod name { }` block is a node of its own: a reference inside
    it is attributed to it, and its child modules resolve from it, so `super::` means the enclosing module, as in
    Rust. The compiler graph (cargo-modules) and this scan then name the same modules."""
    # Every file's module is a possible target (test files too, as before); only production files are nodes.
    modules = {module_of(f): f for f in crate_files}
    nodes = {}
    sources = []
    for f in crate_files:
        if is_test_file(f):
            continue
        m = module_of(f)
        full_text = (REPO / f).read_text(encoding="utf-8", errors="replace")
        text = production_text(full_text)
        ranges = inline_mods(text)
        nodes[m] = {"file": f, "lines": len(full_text.splitlines())}
        for start, end, name in ranges:
            mid = node_id(m, [*enclosing(ranges, start), name])
            modules[mid] = f
            nodes[mid] = {"file": f, "lines": text[start:end].count("\n") + 1}
        sources.append((m, text, ranges))

    children_cache = {}

    def children_of(src):
        # Edition 2018+: a path may start with a child module of the current module without `crate::`. Only child
        # modules count, so local names and std or extern paths add nothing. A test-only child (a file in a tests
        # folder, or a tests.rs) is not one: production code cannot name it, whichever layout (a.rs or a/mod.rs) holds it.
        if src not in children_cache:
            prefix = (src + "::") if src else ""
            children_cache[src] = {
                x[len(prefix) :]
                for x, f in modules.items()
                if x and x.startswith(prefix) and "::" not in x[len(prefix) :] and not is_test_file(f)
            }
        return children_cache[src]

    # The names each module binds by a private `use` (module -> {name: the module the name comes from}).
    imports = {}
    for m, text, ranges in sources:
        for mm in PRIVATE_USE.finditer(text):
            src = node_id(m, enclosing(ranges, mm.start()))
            for path, bound in use_paths(mm.group(1)):
                if len(path) < 2 or not all(re.fullmatch(r"[A-Za-z_]\w*", s) for s in path):
                    continue
                head, rest = path[0], path[1:]
                if head in ("crate", "self", "super"):
                    kind, segs = head, rest
                elif head in children_of(src):
                    kind, segs = "self", path
                else:
                    continue  # std or another crate
                tgt = resolve(src, kind, segs[:-1], modules, []) if segs[:-1] else resolve(src, kind, [], modules, [])
                if tgt in modules and tgt != src:
                    imports.setdefault(src, {})[bound] = tgt

    edges = {}
    for m, text, ranges in sources:

        def source_at(pos, m=m, ranges=ranges):
            return node_id(m, enclosing(ranges, pos))

        refs = []  # (kind, segments, module the path sits in)
        for mm in BRACE.finditer(text):
            src = source_at(mm.start())
            for entry in mm.group(2).split(","):
                item = entry.strip()
                if not item:
                    continue
                head = item.split("::")[0].strip()
                segs = [] if head == "self" else re.findall(r"[A-Za-z_][A-Za-z0-9_]*", head)[:1]
                refs.append((mm.group(1), segs, src))
        for mm in PATH.finditer(text):
            rest = [s for s in mm.group(2).split("::") if s]
            refs.append((mm.group(1), rest, source_at(mm.start())))
        for mm in BARE.finditer(text):
            src = source_at(mm.start())
            if mm.group(1) in children_of(src):
                rest = [mm.group(1)] + [s for s in mm.group(2).split("::") if s]
                refs.append(("self", rest, src))
        for mm in BARE_BRACE.finditer(text):
            src = source_at(mm.start())
            if mm.group(1) in children_of(src):
                refs.append(("self", [mm.group(1)], src))
        for kind, segs, src in refs:
            tgt = resolve(src, kind, segs, modules, [], imports)
            if tgt == src or tgt not in modules:
                continue
            edges[(src, tgt)] = edges.get((src, tgt), 0) + 1
    edges = {k: v for k, v in edges.items() if k[0] in nodes and k[1] in nodes}
    return nodes, edges


def label(m):
    return m or "(crate root)"


def sccs(nodes, edges):
    """Tarjan's strongly connected components (iterative). Returns the groups with more than one member."""
    index = {}
    low = {}
    on = set()
    stack = []
    out = {n: [] for n in nodes}
    for a, b in edges:
        out[a].append(b)
    result = []
    counter = [0]

    for root in nodes:
        if root in index:
            continue
        work = [(root, 0)]
        while work:
            v, i = work.pop()
            if i == 0:
                index[v] = low[v] = counter[0]
                counter[0] += 1
                stack.append(v)
                on.add(v)
            recurse = False
            children = out[v]
            while i < len(children):
                w = children[i]
                i += 1
                if w not in index:
                    work.append((v, i))
                    work.append((w, 0))
                    recurse = True
                    break
                if w in on:
                    low[v] = min(low[v], index[w])
            if recurse:
                continue
            if low[v] == index[v]:
                comp = []
                while True:
                    w = stack.pop()
                    on.discard(w)
                    comp.append(w)
                    if w == v:
                        break
                if len(comp) > 1:
                    result.append(sorted(comp))
            if work:
                parent = work[-1][0]
                low[parent] = min(low[parent], low[v])
    return result


def main():
    files = subprocess.run(
        # Tracked and untracked files alike: a step's new module must be in the scan before it is committed.
        [
            "git",
            "-C",
            str(REPO),
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            "crates/*/src/*.rs",
            "crates/*/src/**/*.rs",
        ],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.split()
    # `--cached` lists a tracked file that is deleted from the working tree too: only the files on disk are scanned.
    files = sorted({f for f in files if (REPO / f).is_file()})

    summary = {}
    graph = {"crates": {}}
    OUT.mkdir(parents=True, exist_ok=True)
    for crate in sorted({crate_of(f) for f in files}):
        cfiles = [f for f in files if crate_of(f) == crate]
        nodes, edges = analyse_crate(cfiles)
        if not nodes:
            continue
        indeg = dict.fromkeys(nodes, 0)
        outdeg = dict.fromkeys(nodes, 0)
        for a, b in edges:
            outdeg[a] += 1
            indeg[b] += 1
        cycles = sccs(nodes, edges)
        graph["crates"][crate] = {
            "nodes": [{"id": m, "label": label(m), "file": nodes[m]["file"], "lines": nodes[m]["lines"]} for m in sorted(nodes)],
            "edges": [{"from": a, "to": b, "weight": w} for (a, b), w in sorted(edges.items())],
            "cycles": cycles,
        }
        summary[crate] = {
            "modules": len(nodes),
            "edges": len(edges),
            "cycles": cycles,
            "top_fan_in": sorted(((indeg[n], label(n)) for n in nodes), reverse=True)[:5],
            "top_fan_out": sorted(((outdeg[n], label(n)) for n in nodes), reverse=True)[:5],
            "isolated": sorted(label(n) for n in nodes if indeg[n] == 0 and outdeg[n] == 0),
        }
        write_dot(crate, nodes, edges)

    (OUT / "graph.json").write_text(json.dumps(graph, indent=2), encoding="utf-8")
    (OUT / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")

    for crate, s in summary.items():
        print(f"{crate}: {s['modules']} modules, {s['edges']} edges, cycles={len(s['cycles'])}")
        for c in s["cycles"]:
            print("   cycle:", " <-> ".join(label(x) for x in c))
    groups = {crate: [[label(x) for x in c] for c in s["cycles"]] for crate, s in summary.items()}
    failures = check_all("scan", groups)
    print(f"text scan: {failures} group(s) not on the allowlist, or stale entries")
    if failures:
        sys.exit(1)


def write_dot(crate, nodes, edges):
    lines = [f'digraph "{crate}" {{', "  rankdir=LR; node [shape=box, fontsize=10];"]
    lines += [f'  "{label(m)}" [label="{label(m)}\\n{nodes[m]["lines"]} lines"];' for m in sorted(nodes)]
    lines += [f'  "{label(a)}" -> "{label(b)}" [label="{w}"];' for (a, b), w in sorted(edges.items())]
    lines.append("}")
    (OUT / f"{crate}.dot").write_text("\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
