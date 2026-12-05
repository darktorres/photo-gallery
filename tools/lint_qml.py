#!/usr/bin/env python3
"""The QML's lint (`just lint-qml`, on every OS), failing on any warning: qmllint's, and the QML compiler's. Every
binding and function must compile to C++ (qmlcachegen, at build time), none left to the interpreter. qmlcachegen falls
back to bytecode quietly, and says why only with --verbose; qmllint's own compiler pass (--compiler) misses much of what
it rejects, so qmlcachegen itself is run here as the build runs it. Run this after a build: it reads the types of each
QML module (the Rust QObjects) from the last build's plugin.qmltypes.

The app's QML is in five modules, one per crate (MODULES below, as build.rs names them). Each is laid out in a run's folder
under target/ (removed at exit), as the build lays it out (qt-build-utils): its qmldir and its plugin.qmltypes, and beside
them, copies of its QML as its qmldir lists them (qml/Main.qml, ...). The modules sit under one import root, so a module
that imports another (pg.gallery.view imports pg.gallery) resolves it as the build does. A module with no QML of its own
(pg.gallery.media) is copied for its types only. A resource file maps each module's resource paths to its copies, which
qmlcachegen resolves the module through. The copies are of the sources as they are now, so the QML can be linted again
without a rebuild. qmllint matches a file to its qmldir entry (Ratings is a singleton only through it) by the path it was
given, so the copies are linted.

Run with the same command on every OS (`just lint-qml`). The qmllint and qmlcachegen calls, and the warnings, are printed as
the crates' qml paths. The Qt kit is PG_QT_DIR (from the environment or .env); its tools are read from its bin folder only,
never from PATH, so another Qt on PATH cannot lint against the wrong types.
"""

import atexit
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from pgtools import fail, load_env_file, qt_kit

REPO = Path(__file__).resolve().parent.parent
CRATES = REPO / "crates"
# The QML modules, by URI, with the folder of their QML (None: no QML of their own, only types). build.rs of each crate
# names the same URI and files.
MODULES = [
    ("pg.gallery", CRATES / "desktop-shared" / "qml"),
    ("pg.gallery.view", CRATES / "desktop-gallery" / "qml"),
    ("pg.gallery.media", None),
    ("pg.gallery.search", CRATES / "desktop-search" / "qml"),
    ("pg.gallery.library", CRATES / "desktop-library" / "qml"),
    ("pg.gallery.app", CRATES / "desktop" / "qml"),
]
SINGLETON_NOT_DECLARED = re.compile(r"^Type (\w+) not declared as singleton in qmldir but using pragma Singleton$")
MEMBER_NOT_FOUND = re.compile(r'^Member "(\w+)" not found on type "(\w+)"$')
WARNING = re.compile(r"^(?:Warning|Error): (.+?):(\d+):(\d+): (.*)$")


def newest_build(uri: str) -> Path:
    """The module's plugin.qmltypes from the build script's output: target/<profile>/build/<crate>/<hash>/out, for each desktop
    crate (their packages are pg-desktop, pg-desktop-shared, and so on). Each crate's build writes its own modules' folders."""
    folder = "/".join(uri.split("."))
    pattern = f"target/*/build/pg-desktop*/*/out/qt-build-utils/qml_modules/{folder}/plugin.qmltypes"
    found = list(REPO.glob(pattern))
    if not found:
        fail(f"no {uri} module in target/: build the app first (just build).")
    return max(found, key=lambda p: p.stat().st_mtime)


def main() -> int:
    load_env_file()
    kit = qt_kit()
    qmllint = str(kit.tool("qmllint"))
    qmlcachegen = str(kit.tool("qmlcachegen"))

    # A folder of its own for this run, removed when it ends: two runs at once (a second `just lint-qml`, or the lint
    # and the build) would otherwise delete each other's copies and stats while they read them.
    (REPO / "target").mkdir(exist_ok=True)
    imports = Path(tempfile.mkdtemp(prefix="qmllint-", dir=REPO / "target"))
    atexit.register(shutil.rmtree, imports, True)

    # Every module's copies, and the path each copy's warnings are reported under (the crate's own folder). `qmldirs` is
    # every module's qmldir, the media module's included: qmlcachegen reads each one an import needs.
    copies: list[tuple[str, Path, list[str]]] = []
    displays: list[tuple[str, str]] = []
    singletons: dict[str, set[str]] = {}
    qmldirs: list[Path] = []
    for uri, source in MODULES:
        build = newest_build(uri)
        module = imports.joinpath(*uri.split("."))
        module.mkdir(parents=True)
        shutil.copy(build, module / "plugin.qmltypes")
        shutil.copy(build.parent / "qmldir", module / "qmldir")
        qmldirs.append(module / "qmldir")
        if source is None:
            copies.append((uri, module, []))
            continue
        names = sorted(p.name for p in source.glob("*.qml"))
        (module / "qml").mkdir()
        for name in names:
            shutil.copy(source / name, module / "qml" / name)
        # The plain QML singletons (`singleton` lines in the qmldir that build.rs writes), and the properties each one's file
        # declares. The qmldir names the files under the module folder, so this runs once the copies are in place.
        for line in (module / "qmldir").read_text(encoding="utf-8").splitlines():
            if line.startswith("singleton "):
                _, name, _, path = line.split()
                text = (module / path).read_text(encoding="utf-8")
                singletons[name] = set(
                    re.findall(r"^\s*(?:readonly\s+)?(?:default\s+)?property\s+\S+\s+(\w+)", text, re.MULTILINE)
                )
        copies.append((uri, module, names))
        displays.append(((module / "qml").as_posix() + "/", source.relative_to(REPO).as_posix() + "/"))

    def display(path: str) -> str:
        """The warning's path as the crate's source: the copy's folder named by the crate's."""
        name = Path(path).as_posix()
        for copy_folder, source_folder in displays:
            name = name.replace(copy_folder, source_folder)
        return name

    warnings: list[str] = []

    def add_warning(path: str, line: str, column: str, message: str) -> None:
        warnings.append(f"{display(path)}:{line}:{column}: {message}")

    # Each module's qmldir is given to the tools: a file's own module and its imports are then the qmldirs' modules.
    imports_args = [arg for qmldir in qmldirs for arg in ("-i", str(qmldir))]

    # qmllint over every module's files at once, against the import root (so the cross-module imports resolve).
    all_files = [module / "qml" / name for _, module, names in copies for name in names]
    report = subprocess.run(
        [qmllint, "-I", str(imports), *imports_args, "--json", "-"] + [str(f) for f in all_files],
        capture_output=True,
        text=True,
        check=False,
    )
    # qmllint writes its JSON report to stdout; a report that does not parse is a failure of the tool itself.
    try:
        data = json.loads(report.stdout)
    except json.JSONDecodeError:
        fail(f"qmllint printed no JSON report (exit {report.returncode}):\n{report.stderr}")
    for file in data.get("files", []):
        for w in file.get("warnings", []):
            # cxx-qt's plugin.qmltypes describes only the Rust-backed types, so qmllint cannot see the plain QML singletons. It
            # then warns that a singleton is not declared as one, or that its properties are not found, though the qmldir
            # declares the singleton and its file declares the property. Only those two warnings, for those cases, are skipped.
            declared = SINGLETON_NOT_DECLARED.match(w["message"])
            if declared and declared.group(1) in singletons:
                continue
            member = MEMBER_NOT_FOUND.match(w["message"])
            if member and member.group(1) in singletons.get(member.group(2), ()):
                continue
            # Some findings (the import checks) come without a position: they are reported at line 0.
            add_warning(file["filename"], str(w.get("line", 0)), str(w.get("column", 0)), f"{w['message']} [{w['id']}]")

    # qmlcachegen, file by file, as the build runs it: each module's own resource file (its qmldir and its files), and the
    # import root for the modules it imports. It says why it left something to the interpreter (--verbose), and lists what
    # it compiled and what it didn't (--dump-aot-stats, into <output>.aotstats): the verdict, should a reason go unsaid.
    # One resource file for every module, as the build has them: each module's qmldir and QML under its import path
    # (/qt/qml/<uri path>/...), so an import of another module resolves through it.
    resources = []
    for uri, module, names in copies:
        # The qmldir's `prefer` path is where the tools look for its typeinfo (plugin.qmltypes), so that file is in it too.
        entries = [
            f'<file alias="qmldir">{module / "qmldir"}</file>',
            f'<file alias="plugin.qmltypes">{module / "plugin.qmltypes"}</file>',
        ]
        entries += [f'<file alias="qml/{name}">{module / "qml" / name}</file>' for name in names]
        resources.append(f'<qresource prefix="/qt/qml/{"/".join(uri.split("."))}">{"".join(entries)}</qresource>')
    qrc = imports / "modules.qrc"
    qrc.write_text(f"<RCC>{''.join(resources)}</RCC>", encoding="utf-8")

    compiled = 0
    functions = 0
    for uri, module, names in copies:
        for name in names:
            out = imports / f"{uri}.{name}.cpp"
            run = subprocess.run(
                [
                    qmlcachegen,
                    *imports_args,
                    "-I",
                    str(imports),
                    "--resource",
                    str(qrc),
                    "--resource-path",
                    f"/qt/qml/{'/'.join(uri.split('.'))}/qml/{name}",
                    "--verbose",
                    "--dump-aot-stats",
                    "--module-id",
                    uri,
                    "-o",
                    str(out),
                    str(module / "qml" / name),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            # Its findings come on stderr, which isn't an error here; a failed run is.
            log = (run.stdout + run.stderr).splitlines()
            if run.returncode != 0:
                fail(f"qmlcachegen failed on {uri} {name}:\n" + "\n".join(log))
            # Each finding is one "Warning:"/"Error:" line (the source line and a caret under it follow).
            for line in log:
                match = WARNING.match(line)
                if match:
                    add_warning(match.group(1), match.group(2), match.group(3), match.group(4))
            stats = json.loads(Path(f"{out}.aotstats").read_text(encoding="utf-8"))
            # The stats list each module's files, and each file's entries (PowerShell flattened these for the Windows lint).
            entries_stats = [e for stat_module in stats["modules"] for mf in stat_module["moduleFiles"] for e in mf["entries"]]
            for entry in entries_stats:
                functions += 1
                if entry["codegenResult"] == 0:
                    compiled += 1
                    continue
                add_warning(
                    str(module / "qml" / name),
                    str(entry["line"]),
                    str(entry["column"]),
                    f"{entry['functionName']} is left to the interpreter: {entry['message']} [aot]",
                )

    # Both tools report some findings alike.
    unique = list(dict.fromkeys(warnings))
    for line in unique:
        print(line)
    total = len(all_files)
    if unique:
        print(f"{len(unique)} QML warning(s); {compiled} of {functions} bindings and functions compiled to C++.")
        return 1
    print(f"QML: no warnings; all {functions} bindings and functions compiled to C++ ({total} files in {len(copies)} modules).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
