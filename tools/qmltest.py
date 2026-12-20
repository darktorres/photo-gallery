#!/usr/bin/env python3
"""The QML tests (`just qmltest`): Qt Quick Test, offscreen, on the QML that stays in QML.

The components are staged as the app's QML modules (target/qmltest/pg/gallery, pg/gallery/view, and so on: one per module, as
the crates have them): each module's QML files and the stubs of its Rust types (crates/desktop/tests/qml/stubs), with a
qmldir entry for each, so a singleton (Ratings) resolves as it does in the app. Without the module, a component beside a
singleton's file (GridCell beside Ratings) takes the file's own type, and Ratings.symbol is not a function. The tests
import the modules their components come from, and check the components only; the stubs stand in for GalleryModel, Shell
and the rest.

The tests run in a host built from crates/desktop/tests/qml_host (Qt Quick Test's main, as qmltestrunner has it) with the
app's image providers as stubs, so the image:// URLs the tests pass resolve as they do in the app.

The mascots are the app's own files (crates/desktop-shared/resources/mascots). The app has them in its resources, and Mascot.qml
loads them by qrc: URL, so they are compiled here into a resource bundle (rcc, from the Qt kit) at the same paths, and the
host registers it (PG_QML_RESOURCES).
"""

import os
import shutil
import subprocess
import sys
from pathlib import Path
from xml.sax.saxutils import escape, quoteattr

from pgtools import REPO, WINDOWS, fail, load_env_file, qt_kit, run

CRATES = REPO / "crates"
TESTS = CRATES / "desktop" / "tests" / "qml"
STUBS = TESTS / "stubs" / "pg" / "gallery"
HOST_SOURCE = CRATES / "desktop" / "tests" / "qml_host"
MASCOTS = CRATES / "desktop-shared" / "resources" / "mascots"
ICONS = CRATES / "desktop-shared" / "resources" / "icons"
# The app's QML modules, each with its crate's qml folder (the media module has no QML) and the stubs of the Rust types
# its components name. The stubs sit in the folder of the module that owns the type (tests/qml/stubs/pg/gallery/<part>),
# so a test imports the modules its components come from, as the app's components do.
MODULES = [
    ("pg.gallery", CRATES / "desktop-shared" / "qml", STUBS),
    ("pg.gallery.view", CRATES / "desktop-gallery" / "qml", STUBS / "view"),
    ("pg.gallery.media", None, STUBS / "media"),
    ("pg.gallery.search", CRATES / "desktop-search" / "qml", STUBS / "search"),
    ("pg.gallery.library", CRATES / "desktop-library" / "qml", STUBS / "library"),
    ("pg.gallery.app", CRATES / "desktop" / "qml", STUBS / "app"),
]
STAGED = REPO / "target" / "qmltest"
# Each platform has its own build folder: CMake's cache names the source folder it was made for, so one folder shared by
# the Windows checkout and the Linux container (both under this repository's target/) fails the other's configure.
# Linux keeps target/qml_host, which the CI job's core-dump step reads.
HOST_BUILD = REPO / "target" / ("qml_host-windows" if WINDOWS else "qml_host")
OUT = REPO / "target" / "qmltest.txt"


def stage() -> None:
    """Stages each QML module the way the app has it: a folder under target/qmltest named for the module (pg/gallery/view for
    pg.gallery.view), holding the module's QML files and the stubs of its Rust types, and a qmldir with an entry for each
    file. A file that declares `pragma Singleton` is a singleton in the qmldir, as the app's build registers it."""
    if STAGED.exists():
        shutil.rmtree(STAGED)
    for uri, qml_dir, stub_dir in MODULES:
        folder = STAGED.joinpath(*uri.split("."))
        folder.mkdir(parents=True)
        files = []
        for source in (stub_dir, qml_dir):
            if source is not None:
                files += sorted(source.glob("*.qml"))
        names = [file.name for file in files]
        if len(names) != len(set(names)):
            fail(f"{uri}: a QML file or stub has the same name as another in the module")
        entries = [f"module {uri}"]
        for file in files:
            shutil.copy(file, folder)
            singleton = "pragma Singleton" in file.read_text(encoding="utf-8")
            entries.append(f"{'singleton ' if singleton else ''}{file.stem} 1.0 {file.name}")
        (folder / "qmldir").write_text("\n".join(entries) + "\n", encoding="utf-8")


def resource_bundle(qt: Path) -> Path:
    """The app's images as a Qt resource bundle, at the paths the QML loads by qrc: URL: the mascots (Mascot.qml,
    qrc:/qt/qml/pg/gallery/resources/mascots/NN.png), the volume-offline mark (VolumeOfflineMark.qml) and the line icons
    (Theme.iconPath, resources/icons/*.svg).

    rcc is the Qt kit's: in libexec on Linux, in bin on Windows. Each file is listed by its own path, so the bundle has the
    app's images, not copies.
    """
    rcc = next((p for p in (qt / "libexec" / "rcc", qt / "bin" / "rcc.exe", qt / "bin" / "rcc") if p.is_file()), None)
    if rcc is None:
        fail(f"no rcc in {qt} (libexec or bin): the Qt kit has the resource compiler; reinstall its tools.")
    files = sorted(MASCOTS.glob("*.png"))
    if not files:
        fail(f"no mascot images in {MASCOTS}")
    entries = [f"    <file alias={quoteattr(f'resources/mascots/{f.name}')}>{escape(str(f))}</file>" for f in files]
    mark = MASCOTS.parent / "volume-offline.svg"
    if not mark.is_file():
        fail(f"no volume-offline mark at {mark}")
    entries.append(f"    <file alias={quoteattr('resources/volume-offline.svg')}>{escape(str(mark))}</file>")
    entries.extend(
        f"    <file alias={quoteattr(f'resources/icons/{icon.name}')}>{escape(str(icon))}</file>"
        for icon in sorted(ICONS.glob("*.svg"))
    )
    entries = "\n".join(entries)
    qrc = STAGED / "resources.qrc"
    bundle = STAGED / "resources.rcc"
    qrc.write_text(f'<RCC>\n  <qresource prefix="/qt/qml/pg/gallery">\n{entries}\n  </qresource>\n</RCC>\n', encoding="utf-8")
    run([str(rcc), "--binary", "-o", str(bundle), str(qrc)], dict(os.environ))
    return bundle


def test_env(qt: Path) -> dict[str, str]:
    """The environment the host runs in: Qt's libraries first, offscreen, and on Windows the fonts' folder.

    Offscreen draws text with FreeType, which reads the fonts from QT_QPA_FONTDIR or else from <Qt>/lib/fonts. Qt no longer
    ships fonts, so that folder is missing and every text draw warns. The app sets the same folder (crates/desktop/cpp/
    gui_app.cpp); this runner doesn't go through that code, so it sets it. Linux finds fonts through fontconfig.
    """
    env = dict(os.environ)
    env["QT_QPA_PLATFORM"] = "offscreen"
    if WINDOWS:
        env["PATH"] = f"{qt / 'bin'};{env.get('PATH', '')}"
        if not env.get("QT_QPA_FONTDIR"):
            env["QT_QPA_FONTDIR"] = str(Path(env.get("WINDIR", "C:\\Windows")) / "Fonts")
    else:
        env["LD_LIBRARY_PATH"] = os.pathsep.join(p for p in [str(qt / "lib"), env.get("LD_LIBRARY_PATH", "")] if p)
    return env


def build_host(env: dict[str, str], qt: Path) -> tuple[Path, Path]:
    """Configures and builds the test executables (CMake, against the Qt kit's packages): the QML host, and the C++ tests of
    the Yandex picture jobs (tests/qml_host/tst_yandex_jobs.cpp). Returns both executables."""
    cmake = shutil.which("cmake")
    if cmake is None:
        fail("cmake is not on PATH: install CMake (the QML test host is built with it)")
    run([cmake, "-S", str(HOST_SOURCE), "-B", str(HOST_BUILD), f"-DCMAKE_PREFIX_PATH={qt}"], env)
    run([cmake, "--build", str(HOST_BUILD), "--config", "Release"], env)
    folder = HOST_BUILD / ("Release" if WINDOWS else "")
    suffix = ".exe" if WINDOWS else ""
    return folder / f"qml_host{suffix}", folder / f"yandex_jobs_test{suffix}"


def main() -> None:
    load_env_file()
    qt = qt_kit().root
    stage()
    env = test_env(qt)
    env["PG_QML_RESOURCES"] = str(resource_bundle(qt))
    host, jobs_test = build_host(env, qt)
    OUT.parent.mkdir(parents=True, exist_ok=True)
    result = subprocess.run(
        [str(host), "-input", str(TESTS), "-import", str(STAGED), "-o", f"{OUT},txt"], cwd=REPO, env=env, check=False
    )
    if OUT.is_file():
        print(OUT.read_text(encoding="utf-8"), end="")
    # The Yandex picture jobs' C++ tests (QtTest, no QML): their own run, their own exit code.
    jobs = subprocess.run([str(jobs_test)], cwd=REPO, env=env, check=False)
    sys.exit(result.returncode or jobs.returncode)


if __name__ == "__main__":
    main()
