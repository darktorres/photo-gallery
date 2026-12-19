#!/usr/bin/env python3
"""Run the real gallery offscreen with the focus input plugin, and check where the keys are after each event.

The optional event file is a JSON array accepted by the small QPA generic plugin in
crates/desktop/tests/focus_input_plugin: key and mouse events, and waits. Every event is followed by a focus snapshot in the
log. The app runs live (no screenshot, so it stays open until every event is logged), on a copy of the screenshot fixture's
catalog under target/focus_live. It never opens the user's catalog.
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

import compare_shots
from pgtools import REPO, fail, load_env_file, qt_kit, run

PLUGIN_SOURCE = REPO / "crates" / "desktop" / "tests" / "focus_input_plugin"
PLUGIN_BUILD = REPO / "target" / "focus_input_plugin"
EVENTS_DEFAULT = REPO / "target" / "focus-events.json"
LOG = REPO / "target" / "focus-events.log"
EXE = REPO / "target" / "debug" / "gallery.exe"
# The fixture the screenshot runs made: its catalog and inputs are copied, never used in place.
FIXTURE = compare_shots.SHOTS / "runs" / "current" / "default"
LIVE = REPO / "target" / "focus_live"


def prepare_run_folder() -> Path:
    """A fresh copy of the fixture's catalog and inputs, as compare_shots makes one for each run."""
    if LIVE.exists():
        shutil.rmtree(LIVE)
    LIVE.mkdir(parents=True)
    shutil.copytree(FIXTURE / "catalog", LIVE / "catalog")
    shutil.copy(FIXTURE / "notes.txt", LIVE)
    for source in compare_shots.INPUT_FILES.values():
        shutil.copy(source, LIVE)
    (LIVE / "crops").mkdir()
    compare_shots.restore_library()
    return LIVE


def run_live(event_path: Path, timeout: float) -> None:
    """Start the app, wait until the plugin has logged every event, then stop it."""
    if not EXE.is_file():
        fail(f"{EXE} is missing: build it with `cargo build -p pg-gallery --bin gallery`")
    folder = prepare_run_folder()
    env = dict(os.environ)
    env["QT_QPA_PLATFORM"] = "offscreen"
    env["QT_PLUGIN_PATH"] = str(PLUGIN_BUILD / "plugins")
    env["QT_QPA_GENERIC_PLUGINS"] = f"focusledger:{event_path}"
    env["PG_FOCUS_EVENT_LOG"] = str(LOG)
    # PG_HOME too: the app writes its logs and state under the home, and a home from the environment would be the live one.
    env["PG_HOME"] = str(folder)
    env["PG_CATALOG_DIR"] = str(folder / "catalog")
    env["PG_PREFS"] = str(folder / "prefs.json")
    if LOG.exists():
        LOG.unlink()
    # Each event but a wait is logged once, the observes included.
    expected = sum(1 for event in json.loads(event_path.read_text(encoding="utf-8")) if event.get("type") != "wait")
    process = subprocess.Popen([str(EXE), f"--mascot={compare_shots.MASCOT}"], env=env, cwd=REPO)
    deadline = time.monotonic() + timeout
    try:
        while True:
            logged = len(LOG.read_text(encoding="utf-8").splitlines()) if LOG.exists() else 0
            if logged >= expected:
                break
            if process.poll() is not None:
                fail(f"the app exited with code {process.returncode} after {logged} of {expected} events; see {LOG}")
            if time.monotonic() > deadline:
                fail(f"the app logged {logged} of {expected} events in {timeout:g} s; see {LOG}")
            time.sleep(0.2)
    finally:
        process.kill()
        process.wait()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--events", type=Path, help="JSON event sequence; defaults to observe, Right, observe")
    parser.add_argument("--expect-focus", default="gridView", help="expected focused item in the final event record")
    parser.add_argument("--timeout", type=float, default=120.0, help="the most to wait for the events, in seconds")
    args = parser.parse_args()

    load_env_file()
    cmake = shutil.which("cmake")
    if cmake is None:
        fail("cmake is required to build the focus input plugin")
    qt = qt_kit().root
    run([cmake, "-S", str(PLUGIN_SOURCE), "-B", str(PLUGIN_BUILD), f"-DCMAKE_PREFIX_PATH={qt}"])
    run([cmake, "--build", str(PLUGIN_BUILD), "--config", "Release"])

    event_path = args.events.resolve() if args.events else EVENTS_DEFAULT
    if args.events is None:
        EVENTS_DEFAULT.parent.mkdir(parents=True, exist_ok=True)
        EVENTS_DEFAULT.write_text(
            json.dumps(
                [
                    {"type": "wait", "ms": 500},
                    {"type": "observe"},
                    {"type": "key", "key": "Right", "action": "press"},
                    {"type": "key", "key": "Right", "action": "release"},
                    {"type": "observe"},
                ]
            ),
            encoding="utf-8",
        )
    else:
        try:
            json.loads(event_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            fail(f"invalid focus event file {event_path}: {error}")

    run_live(event_path, args.timeout)
    try:
        records = [json.loads(line) for line in LOG.read_text(encoding="utf-8").splitlines() if line]
    except (OSError, json.JSONDecodeError) as error:
        fail(f"the app did not write a readable focus log: {error}")
    if not records:
        fail("the app did not receive any focus input events")
    leaves = records[-1].get("focusLeaves", [])
    if args.expect_focus and args.expect_focus not in leaves:
        fail(f"expected focus on {args.expect_focus}, got {leaves}; see {LOG}")
    print(f"focus after the final event: {leaves}")


if __name__ == "__main__":
    sys.exit(main())
